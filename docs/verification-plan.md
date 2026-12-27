# Static solid verification plan

The cases below describe the original acceptance criteria. Match each finding to
the discretization, material, boundary conditions and solver tolerance tested.

## Reproduce the checks

- [Element tests](../crates/core/tests/numerics.rs) and [equilibrium tests](../crates/core/tests/equilibrium.rs) cover the numerical kernels and force and moment balance.
- [Bending and pressure convergence](convergence.md) measures error against analytical solutions across three mesh sizes.
- [The independent plate check](../tools/validation/plate.py) solves the same imported tetrahedra with scikit-fem and compares the fields. Agreement checks the equations on that mesh. It cannot establish that the mesh resolves a stress concentration.
- [Performance measurements](performance.md) include raw samples, tolerances and reproducible commands for the million-node block and fine STEP cases.
- [Agent workflow checks](agent-research.md) run through the same local MCP interface a client uses. They cover face selection, refinement, reopening a study and querying solved fields.

## Scope

Limit v1 to one connected 3D solid, small displacements, static loads and homogeneous isotropic linear elasticity. Exclude contact, plasticity, large rotations and near-incompressibility. Show Young’s modulus `E`, Poisson’s ratio `ν` and units for every preset. A stress plot alone cannot establish safety.

## Workbench priorities

1. **Inspect the setup.** Pair a tree and viewport as in [SolidCraft](https://docs.solidcraft.io/guide/ui-tour.html). Highlight named STEP faces or STL triangle groups and show area, normals, restrained axes and resultant load. Distribute total force by area. Pressure applies traction `−p n` for outward normal `n`. Share region IDs, units and warnings across UI and MCP. Follow [Inventor](https://help.autodesk.com/cloudhelp/2026/ENU/Inventor-Help/files/GUID-1865721C-53ED-441E-9AAA-CCD0CB0C712B.htm) in flagging stale results after edits. Block ambiguous region remaps.
2. **Inspect the mesh.** Confirm STEP units and ask for STL units. Require a [closed, oriented manifold without self-intersections](https://doc.cgal.org/6.1.1/Polygon_mesh_processing/index.html#coref_def_subsec). Preview tetrahedra in section with [global sizing and local refinement](https://gmsh.info/doc/texinfo/#t10) at curves and thin walls. Report counts, volume, [minimum scaled Jacobian](https://gmsh.info/doc/texinfo/#index-gmsh_002fmodel_002fmesh_002fgetElementQualities) and worst cells. Reject inverted or degenerate cells, missing load faces and unconstrained rigid motion. [Four-node tetrahedra](https://docs.software.vt.edu/abaqusv2026/English/SIMACAEELMRefMap/simaelm-c-solidcont.htm) can be too stiff in bending. Refining an STL cannot recover missing curvature.
3. **Inspect results.** Lead with displacement magnitude and von Mises stress. Include signed displacement components, six stress components and support reactions. Overlay the undeformed outline and label the deformation scale. Identify run, coordinates, units and node or element ID in probes and exports. Distinguish raw stress from smoothed contours as [Ansys Mechanical](https://ansyshelp.ansys.com/public/Views/Secured/corp/v261/en/wb_sim/ds_Unaveraged_Results.html) does. Flag [nonconverging peaks](https://www.comsol.com/blogs/how-identify-resolve-singularities-model-meshing) near sharp corners and restraints.

## Proposed acceptance tests

Use mm, N and MPa. Tension is positive. Test prescribed displacements and symmetry directly in the solver if the UI lacks them.

| Case | Setup | Expected result |
|---|---|---|
| [3D patch, step 1](https://docs.software.vt.edu/abaqusv2026/English/SIMACAEVERRefMap/simaver-c-3dpatch.htm) | Irregular tetrahedral unit cube, free interior nodes, `E=10⁶`, `ν=0.25`. Prescribe `ux=0.0005(2x+y+z)` and cyclic permutations on the boundary. | Interior displacements follow the same field. Every element has normal stresses 2000, shear stresses 400 and von Mises 1200. |
| Axial bar | Import a 100 × 10 × 10 bar as both STEP and STL. Set `E=200000`, `ν=0`. Fix x=0 and spread +1000 N axially over x=100. | End `ux=FL/(EA)=0.005`, `σxx=F/A=10`, reaction −1000 N. Doubling force doubles displacement and stress. |
| [Cantilever](https://docs.software.vt.edu/abaqusv2025/English/SIMACAEGSARefMap/simagsa-c-ctmelmformandint.htm) | Length 150 along x, depth 5 along y, width 2.5, `E=70000`, `ν=0`. Clamp x=0. Spread −5 N in y over the tip face in place of the published point load. | Beam estimates with `I=2.5×5³/12` give mean tip `uy≈−3.086` and [bending stress](https://ocw.mit.edu/courses/1-101-introduction-to-civil-and-environmental-engineering-design-i-fall-2006/b304c0d4cac7d7c1876d6d330b90bc3f_analysis2.pdf#page=4) `σxx≈5(150−x)y/I` about mid-depth. At x=75 expect +18 averaged over the upper half of the section. |
| [Thick cylinder](https://docs.software.vt.edu/abaqusv2025/English/SIMACAEVERRefMap/simaver-c-adaptivity-cylinder.htm) | Extrude a quarter annulus of radii 5 and 20 by 5 along z. Set `E=1000`, `ν=0.3`, bore pressure 1, outer wall free. Restrain only normal motion on symmetry cuts and both ends. | Rotate stress into radial and hoop directions. For [plane strain](https://solidmechanics.org/Text/Chapter4_1/Chapter4_1.php#Sect4_1_9), `σr,θ=1/15 ∓ 80/(3r²)`. Around the arc at r=10, z=2.5 expect −0.2 radial, +0.33333 hoop and outward `ur=0.00381333`. |

For patch and bar, target maximum absolute error ≤10⁻⁶ of each field’s peak reference magnitude. For beam and cylinder, halve mesh size twice, including curved boundary spacing. Use area or arc-length means on the same cuts, starting from unaveraged stresses. Target ≤2% displacement and ≤5% stress error on the finest mesh. Apply the same limits to the last refinement change divided by the reference magnitude.

Require the residual on free equations to meet the solver tolerance. Sum applied forces and reactions about a common origin. For loaded cases target net force ≤10⁻⁵ `F` and net moment ≤10⁻⁵ `F L`, where `F` sums applied nodal force magnitudes and `L` is model span. Missing supports and a hole in the STL must each produce a clear error. Record hardware, mesh settings, residual, tolerance, time, peak memory and accuracy for any million-node claim.
