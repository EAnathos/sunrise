# Report failed detached noise column scans (#6307)

`DetachedChunkGenerator::sample_surface_columns` now returns `GenerationError::Failed` for the
whole batch if a column's noise or aquifer sampler fails. The diagnostic names the failing
column and the original error. A successful aquifer result with no substance still selects the
generator's default block. The signature and `GenerationError` variants are unchanged; mods need
no source changes and can use their existing `Failed` handling.
