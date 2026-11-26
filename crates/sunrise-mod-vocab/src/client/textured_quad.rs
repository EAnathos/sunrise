//! Why [`BlockEntityDrawContext::textured_quad`](crate::BlockEntityDrawContext::textured_quad)
//! drew nothing.

use crate::RenderTypeError;

/// Why [`BlockEntityDrawContext::textured_quad`](crate::BlockEntityDrawContext::textured_quad)
/// drew nothing. A refused quad appends no geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: local client draw refusal.
pub enum TexturedQuadError {
    /// The render type handle cannot draw a texture: [`RenderTypeError::Stale`] for a handle of an
    /// earlier resource load, and [`RenderTypeError::Unknown`] for one that
    /// [`RenderAssets::entity_solid`](crate::RenderAssets::entity_solid),
    /// `entity_cutout` or `entity_translucent` did not make (a built-in without a texture, or a
    /// custom render type).
    RenderType(RenderTypeError),
    /// No dynamic texture the render type was made for is live.
    TextureNotLive,
    /// A corner or UV coordinate is not finite.
    NotFinite,
    /// The quad was drawn for a first-person hand, which draws from the shared atlas only.
    HandDraw,
    /// The draw has no room for another quad.
    BatchFull,
}
