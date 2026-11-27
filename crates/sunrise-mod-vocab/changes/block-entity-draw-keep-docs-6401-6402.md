# Block entity draws: `keep` conditions and the entity batch budget (#6401, #6402)

`BlockEntityDrawContext::keep` now documents what the engine already did: a kept draw is
submitted again when the font's glyph atlas is reset, is dropped after 100 game ticks without
being shown, and is not kept when it leaves no room for one more quad in the frame's entity
batch (an exactly full draw included). `block_entity_render_bounding_box` says an infinite
bound is never frustum-culled and that the view distance still applies.

`BlockEntityDrawContext::block` now stays within the draw's entity batch budget as `model`
does: faces past it are left out. Its signature and results are unchanged. Mods need no source
changes.
