//! Plain, exhaustive equivalents of the `#[non_exhaustive]` render-pipeline enums.
//!
//! The engine maps these enums onto its own GPU and shader-pack types in other crates, where a
//! `#[non_exhaustive]` enum can only be matched with a wildcard arm. A wildcard there silently
//! picks a value for a variant added later. Each enum here instead has a `plain` method (or a
//! small accessor) with an exhaustive match in this crate, so a new variant cannot compile
//! without its mapping, and the engine matches the plain type, which is exhaustive, with no
//! wildcard. A plain type's variants are the variants of its source enum, except where the
//! engine needs only a coarser answer (`PrimitiveTopologyPlain`).

use crate::Identifier;
use crate::client::render_pipeline::{
    BlendFactor, BlendOp, DepthCompare, LayeringTransform, PackDepthTarget, PackPassSlot,
    PackProgramMode, PackUniformType, PackUniformValue, PolygonMode, PrimitiveTopology,
    SamplerAddress, SamplerFilter, TextureTransform, VertexAttributeFormat, VertexStepMode,
};

/// [`PackUniformType`] without `#[non_exhaustive]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// no wire: local client shader-pack uniform type, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard; a new variant is added here and in
// `PackUniformType` together.
pub enum PackUniformTypePlain {
    Float,
    Int,
    Vec2,
    Vec3,
    Vec4,
    Mat3,
    Mat4,
}

impl PackUniformType {
    /// This type as an exhaustive enum.
    pub const fn plain(self) -> PackUniformTypePlain {
        match self {
            Self::Float => PackUniformTypePlain::Float,
            Self::Int => PackUniformTypePlain::Int,
            Self::Vec2 => PackUniformTypePlain::Vec2,
            Self::Vec3 => PackUniformTypePlain::Vec3,
            Self::Vec4 => PackUniformTypePlain::Vec4,
            Self::Mat3 => PackUniformTypePlain::Mat3,
            Self::Mat4 => PackUniformTypePlain::Mat4,
        }
    }
}

/// [`PackUniformValue`] without `#[non_exhaustive]`.
#[derive(Clone, Copy, Debug, PartialEq)]
// no wire: local client shader-pack uniform value, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard; a new variant is added here and in
// `PackUniformValue` together.
pub enum PackUniformValuePlain {
    Float(f32),
    Int(i32),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Vec4([f32; 4]),
    Mat3([[f32; 3]; 3]),
    Mat4([[f32; 4]; 4]),
}

impl PackUniformValue {
    /// This value as an exhaustive enum.
    pub const fn plain(self) -> PackUniformValuePlain {
        match self {
            Self::Float(v) => PackUniformValuePlain::Float(v),
            Self::Int(v) => PackUniformValuePlain::Int(v),
            Self::Vec2(v) => PackUniformValuePlain::Vec2(v),
            Self::Vec3(v) => PackUniformValuePlain::Vec3(v),
            Self::Vec4(v) => PackUniformValuePlain::Vec4(v),
            Self::Mat3(v) => PackUniformValuePlain::Mat3(v),
            Self::Mat4(v) => PackUniformValuePlain::Mat4(v),
        }
    }
}

/// [`PackPassSlot`] without `#[non_exhaustive]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// no wire: local client shader-pack execution slot, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard; a new variant is added here and in
// `PackPassSlot` together.
pub enum PackPassSlotPlain {
    Shadow,
    AfterSky,
    AfterOpaqueGbuffers,
    AfterTranslucentGbuffers,
    AfterWeather,
}

impl PackPassSlot {
    /// This slot as an exhaustive enum.
    pub const fn plain(self) -> PackPassSlotPlain {
        match self {
            Self::Shadow => PackPassSlotPlain::Shadow,
            Self::AfterSky => PackPassSlotPlain::AfterSky,
            Self::AfterOpaqueGbuffers => PackPassSlotPlain::AfterOpaqueGbuffers,
            Self::AfterTranslucentGbuffers => PackPassSlotPlain::AfterTranslucentGbuffers,
            Self::AfterWeather => PackPassSlotPlain::AfterWeather,
        }
    }
}

impl PackProgramMode {
    /// Whether the mod's own vertex stage runs beside the pack's fragment stage
    /// ([`Self::ModVertexPackFragment`]); otherwise the pack's program replaces both stages.
    pub const fn uses_mod_vertex_stage(self) -> bool {
        match self {
            Self::PackVertexAndFragment => false,
            Self::ModVertexPackFragment => true,
        }
    }
}

impl PackDepthTarget {
    /// The auxiliary depth target's id, full-depth sampler names and opaque-depth sampler names;
    /// `None` for [`Self::Main`], the pack's own depth, which has no auxiliary plane.
    pub fn aux(&self) -> Option<(&Identifier, &[String], &[String])> {
        match self {
            Self::Main => None,
            Self::Aux {
                id,
                depth_samplers,
                opaque_depth_samplers,
            } => Some((
                id,
                depth_samplers.as_slice(),
                opaque_depth_samplers.as_slice(),
            )),
        }
    }
}

impl LayeringTransform {
    /// The depth bias this layering applies to the model-view matrix (vanilla's
    /// `LayeringTransform`: `+1.0` for `VIEW_OFFSET_Z_LAYERING`, `-1.0` for
    /// `VIEW_OFFSET_Z_LAYERING_FORWARD`), or `None` when it leaves the matrix unchanged.
    pub const fn view_bias(self) -> Option<f32> {
        match self {
            Self::None => None,
            Self::ViewOffsetZ => Some(1.0),
            Self::ViewOffsetZForward => Some(-1.0),
        }
    }
}

/// What a [`TextureTransform`] does to texture coordinates.
#[derive(Clone, Copy, Debug, PartialEq)]
// no wire: local client texture-matrix description, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard.
pub enum TextureTransformPlain {
    /// Leaves coordinates unchanged.
    Identity,
    /// The scrolling enchantment glint matrix (vanilla's `TextureTransform` glint family), scaled
    /// by `scale`.
    Glint { scale: f32 },
    /// Translates coordinates by `[u, v]`.
    Offset([f32; 2]),
}

impl TextureTransform {
    /// This transform as an exhaustive enum. The glint scales are vanilla's: `8.0` for the glint,
    /// `0.5` for the entity glint and `0.16` for the armor entity glint.
    pub const fn plain(self) -> TextureTransformPlain {
        match self {
            Self::Default => TextureTransformPlain::Identity,
            Self::Glint => TextureTransformPlain::Glint { scale: 8.0 },
            Self::EntityGlint => TextureTransformPlain::Glint { scale: 0.5 },
            Self::ArmorEntityGlint => TextureTransformPlain::Glint { scale: 0.16 },
            Self::Offset(uv) => TextureTransformPlain::Offset(uv),
        }
    }
}

/// [`DepthCompare`] without `#[non_exhaustive]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// no wire: local client depth comparison, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard; a new variant is added here and in
// `DepthCompare` together.
pub enum DepthComparePlain {
    Always,
    Less,
    LessEqual,
    Equal,
    NotEqual,
    GreaterEqual,
    Greater,
    Never,
}

impl DepthCompare {
    /// This comparison as an exhaustive enum.
    pub const fn plain(self) -> DepthComparePlain {
        match self {
            Self::Always => DepthComparePlain::Always,
            Self::Less => DepthComparePlain::Less,
            Self::LessEqual => DepthComparePlain::LessEqual,
            Self::Equal => DepthComparePlain::Equal,
            Self::NotEqual => DepthComparePlain::NotEqual,
            Self::GreaterEqual => DepthComparePlain::GreaterEqual,
            Self::Greater => DepthComparePlain::Greater,
            Self::Never => DepthComparePlain::Never,
        }
    }
}

/// [`BlendFactor`] without `#[non_exhaustive]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// no wire: local client blend factor, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard; a new variant is added here and in
// `BlendFactor` together.
pub enum BlendFactorPlain {
    ConstantAlpha,
    ConstantColor,
    DstAlpha,
    DstColor,
    One,
    OneMinusConstantAlpha,
    OneMinusConstantColor,
    OneMinusDstAlpha,
    OneMinusDstColor,
    OneMinusSrcAlpha,
    OneMinusSrcColor,
    SrcAlpha,
    SrcAlphaSaturate,
    SrcColor,
    Zero,
}

impl BlendFactor {
    /// This factor as an exhaustive enum.
    pub const fn plain(self) -> BlendFactorPlain {
        match self {
            Self::ConstantAlpha => BlendFactorPlain::ConstantAlpha,
            Self::ConstantColor => BlendFactorPlain::ConstantColor,
            Self::DstAlpha => BlendFactorPlain::DstAlpha,
            Self::DstColor => BlendFactorPlain::DstColor,
            Self::One => BlendFactorPlain::One,
            Self::OneMinusConstantAlpha => BlendFactorPlain::OneMinusConstantAlpha,
            Self::OneMinusConstantColor => BlendFactorPlain::OneMinusConstantColor,
            Self::OneMinusDstAlpha => BlendFactorPlain::OneMinusDstAlpha,
            Self::OneMinusDstColor => BlendFactorPlain::OneMinusDstColor,
            Self::OneMinusSrcAlpha => BlendFactorPlain::OneMinusSrcAlpha,
            Self::OneMinusSrcColor => BlendFactorPlain::OneMinusSrcColor,
            Self::SrcAlpha => BlendFactorPlain::SrcAlpha,
            Self::SrcAlphaSaturate => BlendFactorPlain::SrcAlphaSaturate,
            Self::SrcColor => BlendFactorPlain::SrcColor,
            Self::Zero => BlendFactorPlain::Zero,
        }
    }
}

/// [`BlendOp`] without `#[non_exhaustive]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// no wire: local client blend operation, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard; a new variant is added here and in
// `BlendOp` together.
pub enum BlendOpPlain {
    Add,
    Subtract,
    ReverseSubtract,
    Min,
    Max,
}

impl BlendOp {
    /// This operation as an exhaustive enum.
    pub const fn plain(self) -> BlendOpPlain {
        match self {
            Self::Add => BlendOpPlain::Add,
            Self::Subtract => BlendOpPlain::Subtract,
            Self::ReverseSubtract => BlendOpPlain::ReverseSubtract,
            Self::Min => BlendOpPlain::Min,
            Self::Max => BlendOpPlain::Max,
        }
    }
}

/// [`VertexAttributeFormat`] without `#[non_exhaustive]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// no wire: local client vertex attribute format, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard; a new variant is added here and in
// `VertexAttributeFormat` together.
pub enum VertexAttributeFormatPlain {
    Float32,
    Float32x2,
    Float32x3,
    Float32x4,
    Float16x2,
    Float16x4,
    Unorm8x2,
    Unorm8x4,
    Snorm8x2,
    Snorm8x4,
    Uint8x2,
    Uint8x4,
    Sint8x2,
    Sint8x4,
    Unorm16x2,
    Unorm16x4,
    Snorm16x2,
    Snorm16x4,
    Uint16x2,
    Uint16x4,
    Sint16x2,
    Sint16x4,
    Uint32,
    Uint32x2,
    Uint32x3,
    Uint32x4,
    Sint32,
    Sint32x2,
    Sint32x3,
    Sint32x4,
    Unorm10_10_10_2,
}

impl VertexAttributeFormat {
    /// This format as an exhaustive enum.
    pub const fn plain(self) -> VertexAttributeFormatPlain {
        use VertexAttributeFormatPlain as P;
        match self {
            Self::Float32 => P::Float32,
            Self::Float32x2 => P::Float32x2,
            Self::Float32x3 => P::Float32x3,
            Self::Float32x4 => P::Float32x4,
            Self::Float16x2 => P::Float16x2,
            Self::Float16x4 => P::Float16x4,
            Self::Unorm8x2 => P::Unorm8x2,
            Self::Unorm8x4 => P::Unorm8x4,
            Self::Snorm8x2 => P::Snorm8x2,
            Self::Snorm8x4 => P::Snorm8x4,
            Self::Uint8x2 => P::Uint8x2,
            Self::Uint8x4 => P::Uint8x4,
            Self::Sint8x2 => P::Sint8x2,
            Self::Sint8x4 => P::Sint8x4,
            Self::Unorm16x2 => P::Unorm16x2,
            Self::Unorm16x4 => P::Unorm16x4,
            Self::Snorm16x2 => P::Snorm16x2,
            Self::Snorm16x4 => P::Snorm16x4,
            Self::Uint16x2 => P::Uint16x2,
            Self::Uint16x4 => P::Uint16x4,
            Self::Sint16x2 => P::Sint16x2,
            Self::Sint16x4 => P::Sint16x4,
            Self::Uint32 => P::Uint32,
            Self::Uint32x2 => P::Uint32x2,
            Self::Uint32x3 => P::Uint32x3,
            Self::Uint32x4 => P::Uint32x4,
            Self::Sint32 => P::Sint32,
            Self::Sint32x2 => P::Sint32x2,
            Self::Sint32x3 => P::Sint32x3,
            Self::Sint32x4 => P::Sint32x4,
            Self::Unorm10_10_10_2 => P::Unorm10_10_10_2,
        }
    }
}

impl VertexStepMode {
    /// Whether the buffer advances once per instance rather than once per vertex.
    pub const fn per_instance(self) -> bool {
        match self {
            Self::Vertex => false,
            Self::Instance => true,
        }
    }
}

/// How a GPU assembles a [`PrimitiveTopology`]'s vertices: the topology the engine's pipeline
/// uses. `Quads`, `Lines`, `Triangles` and `TriangleFan` all draw as triangle lists, because the
/// engine expands them into triangles.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// no wire: local client primitive assembly class, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard.
pub enum PrimitiveTopologyPlain {
    TriangleList,
    TriangleStrip,
    LineList,
    LineStrip,
    PointList,
}

impl PrimitiveTopology {
    /// The assembly class the GPU pipeline of this topology uses.
    pub const fn plain(self) -> PrimitiveTopologyPlain {
        match self {
            Self::Quads | Self::Lines | Self::Triangles | Self::TriangleFan => {
                PrimitiveTopologyPlain::TriangleList
            }
            Self::TriangleStrip => PrimitiveTopologyPlain::TriangleStrip,
            Self::DebugLines => PrimitiveTopologyPlain::LineList,
            Self::DebugLineStrip => PrimitiveTopologyPlain::LineStrip,
            Self::Points => PrimitiveTopologyPlain::PointList,
        }
    }
}

impl PolygonMode {
    /// Whether polygons draw as outlines rather than filled.
    pub const fn is_line(self) -> bool {
        match self {
            Self::Fill => false,
            Self::Line => true,
        }
    }
}

impl SamplerFilter {
    /// Whether the filter blends neighbouring texels.
    pub const fn is_linear(self) -> bool {
        match self {
            Self::Nearest => false,
            Self::Linear => true,
        }
    }
}

/// [`SamplerAddress`] without `#[non_exhaustive]`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
// no wire: local client sampler addressing mode, matched exhaustively by the engine.
// exhaustive: the engine maps each variant with no wildcard; a new variant is added here and in
// `SamplerAddress` together.
pub enum SamplerAddressPlain {
    ClampToEdge,
    Repeat,
    MirroredRepeat,
}

impl SamplerAddress {
    /// This addressing mode as an exhaustive enum.
    pub const fn plain(self) -> SamplerAddressPlain {
        match self {
            Self::ClampToEdge => SamplerAddressPlain::ClampToEdge,
            Self::Repeat => SamplerAddressPlain::Repeat,
            Self::MirroredRepeat => SamplerAddressPlain::MirroredRepeat,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layering_biases_are_vanillas() {
        assert_eq!(LayeringTransform::None.view_bias(), None);
        assert_eq!(LayeringTransform::ViewOffsetZ.view_bias(), Some(1.0));
        assert_eq!(
            LayeringTransform::ViewOffsetZForward.view_bias(),
            Some(-1.0)
        );
    }

    #[test]
    fn texture_transform_plain_keeps_each_glint_scale_and_the_offset() {
        assert_eq!(
            TextureTransform::Default.plain(),
            TextureTransformPlain::Identity
        );
        assert_eq!(
            TextureTransform::Glint.plain(),
            TextureTransformPlain::Glint { scale: 8.0 }
        );
        assert_eq!(
            TextureTransform::EntityGlint.plain(),
            TextureTransformPlain::Glint { scale: 0.5 }
        );
        assert_eq!(
            TextureTransform::ArmorEntityGlint.plain(),
            TextureTransformPlain::Glint { scale: 0.16 }
        );
        assert_eq!(
            TextureTransform::Offset([0.25, -0.5]).plain(),
            TextureTransformPlain::Offset([0.25, -0.5])
        );
    }

    #[test]
    fn a_uniform_value_keeps_its_payload_and_type() {
        assert_eq!(
            PackUniformValue::Vec3([1.0, 2.0, 3.0]).plain(),
            PackUniformValuePlain::Vec3([1.0, 2.0, 3.0])
        );
        assert_eq!(
            PackUniformValue::Int(-4).plain(),
            PackUniformValuePlain::Int(-4)
        );
        assert_eq!(PackUniformType::Mat3.plain(), PackUniformTypePlain::Mat3);
    }

    #[test]
    fn topologies_assemble_as_the_engine_draws_them() {
        assert_eq!(
            PrimitiveTopology::Quads.plain(),
            PrimitiveTopologyPlain::TriangleList
        );
        assert_eq!(
            PrimitiveTopology::TriangleFan.plain(),
            PrimitiveTopologyPlain::TriangleList
        );
        assert_eq!(
            PrimitiveTopology::DebugLineStrip.plain(),
            PrimitiveTopologyPlain::LineStrip
        );
        assert_eq!(
            PrimitiveTopology::Points.plain(),
            PrimitiveTopologyPlain::PointList
        );
    }

    #[test]
    fn the_main_depth_target_has_no_auxiliary_plane() {
        assert!(PackDepthTarget::Main.aux().is_none());
        let id = Identifier::parse("example:aux").unwrap();
        let target = PackDepthTarget::new(id.clone())
            .depth_sampler("a")
            .opaque_depth_sampler("b");
        let (got, depth, opaque) = target.aux().unwrap();
        assert_eq!(got, &id);
        assert_eq!(depth, ["a"]);
        assert_eq!(opaque, ["b"]);
    }
}
