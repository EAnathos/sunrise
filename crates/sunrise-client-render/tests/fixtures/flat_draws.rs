use sunrise_client_render::gfx::Renderer;

/// On a fresh renderer, flat draws start enabled exactly when they are available; when they are
/// not, panics with the first failing condition the renderer's own gate names
/// (`Renderer::flat_draws_unavailable`).
#[track_caller]
pub(super) fn require_at_start(renderer: &Renderer) {
    if renderer.flat_draws() {
        return;
    }
    let reason = renderer
        .flat_draws_unavailable()
        .expect("flat draws are off at start although the device has them");
    panic!("{reason}");
}
