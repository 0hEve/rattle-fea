# Materials and static loads

The presets in [the core](../crates/core/src/boundary.rs) are illustrative inputs for
homogeneous, isotropic, linear elastic solids at room temperature. Verify the grade,
product form, heat treatment and temperature against your own material data before
using results for design. Yield strength is optional reference data. It does not
introduce plasticity or limit the computed stress.

| Preset | Young's modulus (MPa) | Poisson's ratio | Density (kg/m³) | Yield (MPa) | Basis |
| --- | ---: | ---: | ---: | ---: | --- |
| Structural steel (default) | 200000 | 0.30 | 7850 | 250 | Generic example. [A36 bar](https://www.matweb.com/search/datasheet_print.aspx?matguid=d1844977c5c8440cb9a3a967f8909c3a) gives the modulus, density and yield. The example assumes 0.30 for Poisson's ratio. |
| Aluminium 6061-T6 | 68900 | 0.33 | 2700 | 276 | [ASM, typical T6 values and estimated Poisson's ratio](https://asm.matweb.com/search/SpecificMaterial.asp?bassnum=MA6061T6) |
| Titanium Ti-6Al-4V | 113800 | 0.342 | 4430 | 880 | [ASM, annealed grade 5](https://asm.matweb.com/search/specificmaterial.asp?bassnum=mtp641) |
| Brass C26000 OS050 | 110000 | 0.375 | 8530 | 105 | [MatWeb, OS050 flat products and tubing](https://apm.matweb.com/search/DataSheet.aspx?MatGUID=417a313fcec84ec7a54507c813b7fe47&ckck=1) |
| Mild steel AISI 1018 | 205000 | 0.29 | 7870 | 370 | [MatWeb, cold drawn](https://asia.matweb.com/search/SpecificMaterialPrint.asp?bassnum=m1018a) |
| Stainless steel AISI 304 | 193000 | 0.29 | 8000 | 215 | [ASM, lower end of the reported modulus range](https://asm.matweb.com/search/specificmaterial.asp?bassnum=mq304a) |

For a custom material, give it a name and use positive, finite values for modulus,
density and any specified yield strength. [Isotropic stability](https://docs.software.vt.edu/abaqusv2026/English/SIMACAEMATRefMap/simamat-c-linearelastic.htm)
requires `-1 < poisson < 0.5`. Above 0.49 the core warns about artificial stiffness
in nearly incompressible solids. Avoid relying on linear tetrahedra in that regime.

## How loads reach the nodes

A face selection uses its ID on the current mesh. Each triangle contributes to all
three of its nodes. Contributions at a shared node add together.

- **Force** is a total vector in N in the global frame. Each triangle receives the
  fraction of the total given by its area divided by the selected area.
- **Pressure** is in MPa (N/mm²). Positive pressure pushes inward. A triangle
  of area `A` and outward unit normal `n` receives `-p A n`. This uses each triangle's
  orientation, so a curved surface can carry pressure even if its average normal vanishes.
- **Gravity** is an acceleration vector in m/s². A tetrahedron of volume `V` in mm³
  has mass `density_kg_m3 × V × 10⁻⁹` kg. Each node receives one quarter of that
  mass times the acceleration. A 100 × 10 × 10 mm block of the default steel
  weighs 0.770085 N under 9.81 m/s².

Each locked global axis imposes zero displacement. Overlapping restraints combine.
Each connected solid needs enough independent restraints to remove [three translations
and three rotations](https://doc.comsol.com/6.3/doc/com.comsol.help.sme/sme_ug_modeling.05.081.html).
This check detects free rigid motion. It cannot certify the physical support design
or detect every internal mechanism in a malformed mesh.

Loads on locked directions contribute to support reactions. A study still needs
a nonzero load on at least one free direction. A closed surface under uniform
pressure can pass this check with zero resultant force and moment. Equal and
opposite pressures on the same triangles cancel at every node and cannot drive
a solve on their own.

Run `cargo test -p rattle-core --test boundaries` to check the nodal loads, moments,
mass and restraint rank on small meshes with hand-calculated reference values.

To check preparation at the node limit, run the optional release test below.
It builds a 99 mm cube with 99 cells per side and clamps the low X face. Uniform
pressure on all faces balances globally. The 500 N downward tip load and gravity
give a combined vertical force of −574.7212705415 N. The timer covers preparation
only, excluding mesh generation and the displacement solve.

```sh
cargo test --release -p rattle-core --test boundaries million_node_loading -- --ignored --nocapture
```

On Apple Silicon, the [Rattle MPE 2026.12.23.3 toolchain](rattle-toolchain.md)
can also compile and run the [load integration module](../crates/core/src/boundary/integration.rt)
against a known tetrahedron. This optional check uses the repository's compiler wrapper.

```sh
cargo test -p rattle-core --test boundaries rattle_load_integration -- --ignored
```
