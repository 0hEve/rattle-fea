# Designing Rattle FEA for coding agents

These design notes record the original research and proposed interface.
Use the [current tool reference](mcp.md) for exact arguments and limits.
The [working bracket example](../examples/mcp/bracket.py) starts from STEP,
checks the three intended faces, solves and saves a reusable study.

The [native build workflow](../.github/workflows/native.yml) exercises the
stdio server against actual STEP and STL files on macOS, Windows and Linux.
To repeat the CAD tests locally, [install Gmsh](install-gmsh.md) and run
`cargo test --locked -p rattle-mcp -- --ignored --skip million_node --test-threads=1`.
The separate million-node tests can be run with
`cargo test --release --locked -p rattle-mcp million_node -- --ignored --test-threads=1`.

An agent should be able to explain **which surface took the load, in what units,
on which revision, and how the answer was checked** without reading a million
node records.

## What to borrow

- [Ansys PyMechanical MCP](https://github.com/ansys/pymechanical-mcp/blob/main/examples/static_structural_workflow.md)
  targets beam ends with named geometry selections before applying supports and
  loads. Keep those names through meshing, solving and result queries.
- [SolidCraft's MCP tools](https://github.com/tangency-labs/solidcraft/blob/main/docs/mcp.md)
  expose face geometry through `body_topology`, compact measurements, checked
  batches with `dry_run` and `expect`, and `pending` for unfinished work.
  Share one command engine between the desktop and headless server.
- [OpenAI](https://developers.openai.com/api/docs/guides/function-calling) and
  [Anthropic](https://www.anthropic.com/research/writing-tools-for-agents)
  recommend a small set of tools organized around tasks. Combine related edits,
  constrain choices in `inputSchema` and expose detailed help on demand.
  Keep tool order stable for prompt caching.

## Local protocol and project state

Follow the [Model Context Protocol (MCP) 2026-07-28 stdio binding](https://modelcontextprotocol.io/specification/2026-07-28/basic/transports/stdio).
The client starts Rattle as a subprocess. Exchange one UTF-8 JSON-RPC message
per line. Reserve stdout for MCP, log to stderr and exit when stdin closes.
Implement [`server/discover`](https://modelcontextprotocol.io/specification/2026-07-28/basic/versioning)
even though clients can skip it. Read the protocol version and capabilities from
[`params._meta`](https://modelcontextprotocol.io/specification/2026-07-28/basic)
on every modern request and include `resultType` in results. Test the
[legacy `initialize` handshake](https://modelcontextprotocol.io/specification/2025-11-25/basic/lifecycle)
separately for older clients.

Persist projects, revisions and run records independently of the connection.
Pass `project_id` explicitly. Allow parallel snapshot reads. Serialize edits per
project across processes and check `expected_revision` at commit. On conflict,
return the current revision and request a fresh inspection.

## Make the setup verifiable

1. **Import.** Read [STEP units](https://occt3d.com/dev/doc/refman/html/class_s_t_e_p_control___reader.html)
   and require an explicit length unit for [STL import](https://docs.mcneel.com/rhino/8/help/en-us/fileio/stereolithography_stl_import_export.htm).
   Echo source units, conversion, frame and bounds. Reject ambiguous units.
   Use fields like `E_MPa`, `size_mm`, `total_force_N` (vector distributed over
   the entire selection by area) and `pressure_MPa` (scalar, positive inward).
   Check the resultant force after meshing.
2. **Select.** Scope face IDs to a geometry revision. Match by body, surface type,
   plane position and outward normal or cylinder axis and radius, with explicit
   tolerances. For STL, group adjacent triangles into [patches](https://gmsh.info/doc/texinfo/gmsh.html#t13)
   using a recorded feature angle. Return IDs in stable order with area, centroid
   and a point on each face. Check expected count before pagination. Reject
   stale, empty or ambiguous picks with candidate summaries. After remeshing,
   rebuild boundary facet sets from named regions and verify coverage and area.
3. **Batch.** Validate and stage setup steps in one tool call. Commit once only
   if all steps and expectations pass and `dry_run` is false. Keep solves and
   exports separate. Check material ranges, inverted elements, unrestrained
   components and conflicting constraints before solving. Use
   [tool errors](https://modelcontextprotocol.io/specification/2026-07-28/server/tools)
   (`isError: true`) with code, step, field, observed value and repair hint for
   model failures. Use JSON-RPC errors for malformed requests or unknown tools.

## Solve once and inspect progressively

- Pin each job to an immutable revision. Atomically register a request key and
  input digest before enqueueing. Return the same job ID on identical retries
  and reject key reuse with changed inputs. After a timeout, look up the job
  by key. Expose progress and explicit job cancellation independently of the
  original RPC. Mark abandoned jobs interrupted on restart.
- Cap the default `structuredContent` summary at 4 KiB. Validate against
  `outputSchema` and mirror the JSON as text for compatibility. Include run ID,
  revision, mesh counts, timings, convergence status, residual and tolerance,
  reactions, force and moment imbalance, displacement and von Mises extrema
  with units, locations and averaging method. Flag truncation and link to
  omitted warnings and details.
- Filter fields by region and component. Page by stable entity ID within a run,
  with row and byte caps, total count and next cursor. Offer full-precision
  exports by run-scoped artifact ID with format, size, checksum and expiry. Enforce
  [workspace access](https://modelcontextprotocol.io/docs/2026-07-28/tutorials/security/security_best_practices)
  on every read and write. Reject path escapes, including symlinks, and require
  explicit overwrite permission.

## Example acceptance test

1. Import a 100 × 10 × 10 mm bar along global X, starting at x = 0. Assume
   the server returns project `bar`, revision 1 and body `bar`.
2. Preview this setup batch. If it passes, replay with `dry_run: false` at
   the same revision.

   ```json
   {
     "project_id": "bar", "expected_revision": 1, "dry_run": true,
     "steps": [
       {"op":"material", "E_MPa":200000, "nu":0},
       {"op":"end_faces", "body":"bar", "tol_mm":0.001,
        "planes":[{"name":"fixed","x_mm":0,"outward":"-X"},
                  {"name":"pull","x_mm":100,"outward":"+X"}],
        "expect_each":{"count":1,"area_mm2":100,"area_tol_mm2":0.01}},
       {"op":"fix", "region":"fixed"},
       {"op":"load", "region":"pull", "total_force_N":[1000,0,0]},
       {"op":"mesh_size", "size_mm":2}
     ]
   }
   ```

3. Solve the returned revision and query both regions. With Poisson's ratio zero,
   [uniform axial loading](https://mechref.engr.illinois.edu/sol/axial.html)
   gives 10 MPa axial stress (`F/A`), 0.005 mm extension (`FL/(EA)`) at `pull`
   and −1000 N X reaction at `fixed`. Check each against a declared tolerance.
4. Retry a timed-out solve with its original key and verify one job. Split the
   loaded face and repeat setup at the new revision. Expect two candidates for
   `pull`, a count error and no edits. Track selection accuracy, tool calls,
   response bytes and elapsed time on both small and million-node cases.
