use sunrise_client_render::gfx::Renderer;

/// On a fresh renderer, flat draws start enabled exactly when they are available.
#[track_caller]
pub(super) fn require_at_start(renderer: &Renderer) {
    assert!(
        renderer.flat_draws(),
        "flat draws unavailable: flat draws need max_storage_buffer_binding_size >= 256 MiB; \
         this device reports {} bytes",
        renderer.device.limits().max_storage_buffer_binding_size,
    );
}
