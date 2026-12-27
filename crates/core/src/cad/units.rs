//! Check the length assignments of STEP shape representations. OpenCASCADE
//! still interprets the units and converts the geometry, including non-SI units.
use anyhow::{bail, ensure, Result};
use std::collections::{BTreeSet, HashMap};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};

// On reaching a scan limit, preserve the original file and warn.
const MAX_RECORD: usize = 256 * 1024;
const MAX_ENTRIES: usize = 65_536;
const UNVERIFIED: &str = "STEP scale uncertain. Could not verify one length unit per 3D shape context. Check the raw STEP units and imported bounds in mm before solving.";

/// Scan exactly the bytes staged for Gmsh, without loading the model into RAM.
pub(super) fn stage(input: File, mut output: File) -> Result<Option<&'static str>> {
    let len = input.metadata()?.len();
    let mut reader = BufReader::with_capacity(64 * 1024, input.take(len.saturating_add(1)));
    let mut scan = Scan::default();
    let mut complete = true;
    loop {
        let bytes = reader.fill_buf()?;
        if bytes.is_empty() {
            break;
        }
        output.write_all(bytes)?;
        complete = complete && scan.feed(bytes).is_some();
        let n = bytes.len();
        reader.consume(n);
    }
    ensure!(
        reader.get_ref().limit() == 1,
        "STEP file changed during import"
    );
    if !complete || scan.state != State::Text || scan.data || !scan.record.is_empty() {
        return Ok(Some(UNVERIFIED));
    }
    scan.index.check()
}

#[derive(Default, PartialEq, Clone, Copy)]
enum State {
    #[default]
    Text,
    Quote(u8),
    Slash,
    Comment,
    Star,
}

#[derive(Default)]
struct Scan {
    state: State,
    string_tail: [u8; 3],
    separated: bool,
    record: String,
    data: bool,
    index: Index,
}

impl Scan {
    // A doubled apostrophe closes and immediately reopens a string.
    fn feed(&mut self, bytes: &[u8]) -> Option<()> {
        use State::*;
        for &b in bytes {
            if self.state == Text && b <= b' ' {
                self.separated = true;
                continue;
            }
            self.state = match (self.state, b) {
                (Text, b'/') => {
                    self.separated = true;
                    Slash
                }
                (Slash, b'*') => Comment,
                (Slash, _) => return None,
                (Star, b'/') => Text,
                (Comment | Star, b'*') => Star,
                (Comment | Star, _) => Comment,
                (Quote(q), c) => {
                    // The legacy Part 21 page escape can encode an apostrophe.
                    let escaped = self.string_tail == *b"\\S\\";
                    self.string_tail = [self.string_tail[1], self.string_tail[2], c];
                    if c == q && !escaped {
                        Text
                    } else {
                        Quote(q)
                    }
                }
                (Text, b'\'' | b'"') => {
                    self.string_tail = [0; 3];
                    self.record.push('?');
                    Quote(b)
                }
                (Text, b';') => {
                    let row = self.record.as_str();
                    if row == "DATA" || row.starts_with("DATA(") {
                        self.data = true;
                    } else if row == "ENDSEC" {
                        self.data = false;
                    } else if self.data && row.starts_with('#') {
                        self.index.add(row)?;
                    }
                    self.record.clear();
                    Text
                }
                (Text, _) => {
                    // OpenCASCADE can miss a keyword or reference split by
                    // whitespace or comments, even a line break within a name.
                    let word = |c: u8| {
                        c.is_ascii_alphanumeric() || matches!(c, b'_' | b'#' | b'.' | b'+' | b'-')
                    };
                    if self.separated
                        && word(b)
                        && self.record.as_bytes().last().is_some_and(|&c| word(c))
                    {
                        return None;
                    }
                    self.separated = false;
                    self.record.push(b as char);
                    Text
                }
            };
            if self.record.len() > MAX_RECORD {
                return None;
            }
        }
        Some(())
    }
}

fn id(value: &str) -> Option<u64> {
    value.strip_prefix('#')?.parse().ok()
}

enum Unit {
    Metre,
    Conversion(u64),
    Measure(u64),
    Other,
}

// Read one NAME(...) component, without descending into its argument lists.
fn component(body: &str) -> Option<(&str, &str, &str)> {
    let (name, rest) = body.split_once('(')?;
    if name.bytes().any(|b| b.is_ascii_lowercase()) {
        return None;
    }
    let mut depth = 1usize;
    let end = rest.find(|c| {
        match c {
            '(' => depth += 1,
            ')' => depth -= 1,
            _ => {}
        }
        depth == 0
    })?;
    Some((name, &rest[..end], &rest[end + 1..]))
}

fn unit_kind(name: &str, args: &str, length: bool) -> Option<Unit> {
    match (name, length) {
        ("SI_UNIT", true) => {
            const PREFIXES: &[&str] = &[
                "$", ".EXA.", ".PETA.", ".TERA.", ".GIGA.", ".MEGA.", ".KILO.", ".HECTO.",
                ".DECA.", ".DECI.", ".CENTI.", ".MILLI.", ".MICRO.", ".NANO.", ".PICO.", ".FEMTO.",
                ".ATTO.",
            ];
            PREFIXES
                .contains(&args.strip_suffix(",.METRE.")?)
                .then_some(Unit::Metre)
        }
        ("SI_UNIT", false) if !args.ends_with(",.METRE.") => Some(Unit::Other),
        ("CONVERSION_BASED_UNIT", true) => Some(Unit::Conversion(id(args.rsplit_once(',')?.1)?)),
        ("CONVERSION_BASED_UNIT", false) => Some(Unit::Other),
        ("MEASURE_WITH_UNIT" | "LENGTH_MEASURE_WITH_UNIT", _) => {
            let (value, base) = args.strip_prefix("LENGTH_MEASURE(")?.split_once("),")?;
            let value = value.parse::<f64>().ok()?;
            (value.is_finite() && value > 0.).then_some(Unit::Measure(id(base)?))
        }
        _ => None,
    }
}

#[derive(Default)]
struct Index {
    // Resolve forward references after reading all DATA sections. A conversion
    // factor or uncertainty can reference a different, unassigned length unit.
    shapes: BTreeSet<u64>,
    contexts: HashMap<u64, Vec<u64>>,
    units: HashMap<u64, Unit>,
    references: usize,
}

impl Index {
    fn add(&mut self, row: &str) -> Option<()> {
        let (key, mut body) = row.split_once('=')?;
        // Skip ordinary geometry records, including potentially long point lists.
        if let Some(compound) = body.strip_prefix('(') {
            body = compound.strip_suffix(')')?;
        } else {
            let name = body.split_once('(')?.0;
            if !name.ends_with("SHAPE_REPRESENTATION")
                && !matches!(name, "LENGTH_MEASURE_WITH_UNIT" | "MEASURE_WITH_UNIT")
            {
                return Some(());
            }
        }
        let key = id(key)?;
        let mut shape = false;
        let mut representation = None;
        let mut spatial = false;
        let mut context = false;
        let mut assignment = None;
        let mut unit = None;
        let mut length = false;
        let mut named = false;
        while !body.is_empty() {
            let (name, args, rest) = component(body)?;
            body = rest;
            match name {
                "GEOMETRIC_REPRESENTATION_CONTEXT" => spatial = args.parse::<u32>() == Ok(3),
                "REPRESENTATION_CONTEXT" => context = true,
                "GLOBAL_UNIT_ASSIGNED_CONTEXT" => {
                    if assignment.replace(args).is_some() {
                        return None;
                    }
                }
                "NAMED_UNIT" => named = true,
                "LENGTH_UNIT" if !length && args.is_empty() => length = true,
                "LENGTH_UNIT" => return None,
                "SI_UNIT"
                | "CONVERSION_BASED_UNIT"
                | "MEASURE_WITH_UNIT"
                | "LENGTH_MEASURE_WITH_UNIT"
                    if !args.is_empty() =>
                {
                    if unit.replace((name, args)).is_some() {
                        return None;
                    }
                }
                "REPRESENTATION" => representation = Some(args),
                _ if name.ends_with("SHAPE_REPRESENTATION") => {
                    shape = true;
                    if !args.is_empty() {
                        representation = Some(args);
                    }
                }
                _ => {}
            }
        }
        if shape {
            let (_, context) = representation?.split_once("),")?;
            self.shapes.insert(id(context.split(',').next()?)?);
        }
        // Incomplete complex instances can make OpenCASCADE default to mm.
        // Leave those references unresolved so only affected shapes warn.
        if spatial && context {
            let mut units = Vec::new();
            if let Some(group) = assignment {
                let list = group.strip_prefix('(')?.strip_suffix(')')?;
                for reference in list.split(',') {
                    self.references += 1;
                    if self.references > MAX_ENTRIES {
                        return None;
                    }
                    units.push(id(reference)?);
                }
            }
            if self.contexts.insert(key, units).is_some() {
                return None;
            }
        }
        if let Some(kind) = unit
            .filter(|_| !length || named)
            .and_then(|(name, args)| unit_kind(name, args, length))
        {
            if self.units.insert(key, kind).is_some() {
                return None;
            }
        }
        (self.shapes.len() + self.contexts.len() + self.units.len() <= MAX_ENTRIES).then_some(())
    }

    // Follow e.g. foot -> 12 inches -> 25.4 mm, without calculating a scale.
    // Bound the walk even for cycles and many references to the same chain.
    fn is_length(&self, mut key: u64) -> Option<bool> {
        for depth in 0..8 {
            match self.units.get(&key)? {
                Unit::Metre => return Some(true),
                Unit::Other if depth == 0 => return Some(false),
                Unit::Conversion(factor) => match self.units.get(factor)? {
                    Unit::Measure(base) => key = *base,
                    _ => return None,
                },
                _ => return None,
            }
        }
        None
    }

    fn check(&self) -> Result<Option<&'static str>> {
        let mut uncertain = self.shapes.is_empty();
        for context in &self.shapes {
            let Some(references) = self.contexts.get(context) else {
                uncertain = true;
                continue;
            };
            let mut lengths = 0;
            let mut resolved = true;
            for reference in references {
                match self.is_length(*reference) {
                    Some(true) => lengths += 1,
                    Some(false) => {}
                    None => resolved = false,
                }
            }
            if lengths > 1 || (resolved && lengths == 0) {
                let issue = if lengths > 1 {
                    "multiple length units"
                } else {
                    "no length unit"
                };
                bail!("STEP 3D shape context #{context} has {issue}. Re-export with one length unit per context. Check the raw STEP units and imported bounds in mm before solving.");
            }
            uncertain |= !resolved;
        }
        Ok(uncertain.then_some(UNVERIFIED))
    }
}

#[cfg(test)]
mod tests;
