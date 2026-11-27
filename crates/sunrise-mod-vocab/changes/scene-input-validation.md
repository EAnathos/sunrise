`DrawContext::draw_scene` now rejects a nonfinite view or clock on the blocks-only path
with the documented `BadView` or `BadClock` error. A nonpositive or nonfinite scale is
rejected before a living scene can consume an animation slot or advance its state.
