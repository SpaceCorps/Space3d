//! Tests of the renderer on Windows' software adapter, WARP (in `tests/`), kept out of the renderer's crates so
//! that changing one rebuilds nothing that depends on them. WARP needs no graphics card, so every Windows PC
//! runs them; elsewhere, and under `SPACE3D_NO_GPU`, they skip.
