//! Cached standalone GPU textures backing [`mod_api::TextureSource::StandaloneTexture`], and the
//! view IDs a mod pipeline's set-1 bind-group cache keys textures by.
//!
//! A standalone texture is decoded and uploaded on first use and kept until the next world close
//! or resource reload ([`ModTextures::clear`]); a texture that cannot be read or decoded is
//! remembered as refused until then.

use mod_api::{Identifier, PipelineDrawError};
use std::collections::BTreeMap;

/// Reserved view IDs for engine-owned textures (never issued to cached standalone views).
pub const ATLAS_VIEW_ID: u64 = 1;
pub const LIGHTMAP_VIEW_ID: u64 = 2;
pub const WORLD_DEPTH_VIEW_ID: u64 = 3;
const FIRST_CUSTOM_VIEW_ID: u64 = 16;
/// Set on the view ID of a dynamic texture, whose ID is its GPU texture's revision from the HUD's
/// own counter: that keeps it apart from the IDs above, which a bind group's cache key shares.
pub const DYNAMIC_VIEW_ID_BIT: u64 = 1 << 63;

struct CachedStandaloneTexture {
    view_id: u64,
    view: wgpu::TextureView,
}

/// Standalone textures decoded for mod pipelines, owned by `Renderer`.
pub struct ModTextures {
    next_view_id: u64,
    standalone: BTreeMap<Identifier, Option<CachedStandaloneTexture>>,
}

impl Default for ModTextures {
    fn default() -> Self {
        Self {
            next_view_id: FIRST_CUSTOM_VIEW_ID,
            standalone: BTreeMap::new(),
        }
    }
}

impl ModTextures {
    /// Resolve or lazily decode+upload a standalone PNG texture asset (`id`), using `read_png`
    /// to fetch raw PNG bytes from the active resource stack on a cache miss.
    pub fn resolve(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        id: &Identifier,
        read_png: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Result<(u64, wgpu::TextureView), PipelineDrawError> {
        if let Some(cached) = self.standalone.get(id) {
            return cached
                .as_ref()
                .map(|c| (c.view_id, c.view.clone()))
                .ok_or(PipelineDrawError::InvalidBinding);
        }
        let Some(png_bytes) = read_png() else {
            self.standalone.insert(id.clone(), None);
            return Err(PipelineDrawError::InvalidBinding);
        };
        let Ok((w, h, rgba)) = crate::sprites::decode_rgba(&png_bytes) else {
            self.standalone.insert(id.clone(), None);
            return Err(PipelineDrawError::InvalidBinding);
        };
        let max_dim = device.limits().max_texture_dimension_2d;
        if w == 0 || h == 0 || w > max_dim || h > max_dim {
            self.standalone.insert(id.clone(), None);
            return Err(PipelineDrawError::InvalidBinding);
        }
        let (_texture, view) =
            create_rgba_texture(device, queue, "Mod standalone texture", [w, h], &rgba);
        let view_id = self.alloc_view_id();
        self.standalone.insert(
            id.clone(),
            Some(CachedStandaloneTexture {
                view_id,
                view: view.clone(),
            }),
        );
        Ok((view_id, view))
    }

    fn alloc_view_id(&mut self) -> u64 {
        let id = self.next_view_id;
        self.next_view_id = self
            .next_view_id
            .checked_add(1)
            .expect("mod texture view id exhausted");
        id
    }

    /// Forget every cached texture (called on world close and resource reload).
    pub fn clear(&mut self) {
        self.standalone.clear();
    }
}

pub(crate) fn create_rgba_texture(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    size: [u32; 2],
    rgba: &[u8],
) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    upload_rgba_texture(queue, &texture, size, rgba);
    let view = texture.create_view(&Default::default());
    (texture, view)
}

fn upload_rgba_texture(queue: &wgpu::Queue, texture: &wgpu::Texture, size: [u32; 2], rgba: &[u8]) {
    queue.write_texture(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(size[0] * 4),
            rows_per_image: Some(size[1]),
        },
        wgpu::Extent3d {
            width: size[0],
            height: size[1],
            depth_or_array_layers: 1,
        },
    );
}

impl super::mod_gpu::ModGpuResources {
    /// Forget the cached standalone textures (called on world close and resource reload).
    pub fn clear_mod_textures(&self) {
        self.textures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// Resolve or lazily decode+upload a standalone PNG texture asset.
    pub fn resolve_mod_standalone_texture(
        &self,
        id: &Identifier,
        read_png: impl FnOnce() -> Option<Vec<u8>>,
    ) -> Result<(u64, wgpu::TextureView), PipelineDrawError> {
        self.textures
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resolve(&self.device, &self.queue, id, read_png)
    }
}
