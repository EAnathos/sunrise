use sunrise_client_render::gfx::Renderer;

/// On a fresh renderer, flat draws start enabled exactly when they are available
/// (`gfx/flat.rs` `wanted`: `SUNRISE_FLAT_DRAWS` not 0, and `supported`: the downlevel flags
/// `VERTEX_STORAGE` and `COMPUTE_SHADERS`, 3 storage buffers per shader stage, and a storage
/// binding as large as the arena's page). The message names the first failing condition the
/// renderer's public surface can read; the downlevel flags and the page size (`arena::PAGE_BYTES`)
/// are not public, so otherwise it lists those conditions with the limits that can be read.
#[track_caller]
pub(super) fn require_at_start(renderer: &Renderer) {
    if renderer.flat_draws() {
        return;
    }
    let limits = renderer.device.limits();
    let reason = if std::env::var("SUNRISE_FLAT_DRAWS").as_deref() == Ok("0") {
        "SUNRISE_FLAT_DRAWS=0 turns flat draws off".to_string()
    } else if limits.max_storage_buffers_per_shader_stage < 3 {
        format!(
            "max_storage_buffers_per_shader_stage is {}, flat draws need at least 3",
            limits.max_storage_buffers_per_shader_stage
        )
    } else {
        format!(
            "one of: the VERTEX_STORAGE or COMPUTE_SHADERS downlevel flag is missing (the \
             renderer does not expose them), or max_storage_buffer_binding_size ({} bytes) is \
             below the section arena's page size (`arena::PAGE_BYTES`, not public)",
            limits.max_storage_buffer_binding_size
        )
    };
    panic!("flat draws unavailable: {reason}");
}
