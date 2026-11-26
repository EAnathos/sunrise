//! Retained GPU uniform buffers backing [`mod_api::UniformBufferRef`].
//!
//! Uniform buffer sizes are bounded strictly by `device.limits().max_uniform_buffer_binding_size`
//! and `device.limits().max_buffer_size` (zero uncited per-mod cap). Handles are generational,
//! owner-checked, and retired on mod disable, world close, resource reload, or explicit
//! [`mod_api::UniformBufferRef::release`].

use super::handle_table::HandleTable;
use mod_api::__private::game::Fields;
use mod_api::{BufferError, BufferRangeError, PipelineDrawError, UniformBufferRef};
use std::collections::BTreeSet;

struct ModUniformBuffer {
    buffer: wgpu::Buffer,
    byte_len: u64,
}

/// Generational store of retained GPU [`UniformBufferRef`] buffers owned by `Renderer`.
#[derive(Default)]
pub struct ModUniformBuffers {
    buffers: HandleTable<ModUniformBuffer>,
}

impl ModUniformBuffers {
    /// Allocate a retained GPU uniform buffer initialized with `bytes`.
    pub fn create_uniform_buffer(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        owner: Option<&'static str>,
        bytes: &[u8],
    ) -> Result<UniformBufferRef, BufferError> {
        if bytes.is_empty() {
            return Err(BufferError::Empty);
        }
        if !bytes.len().is_multiple_of(4) {
            return Err(BufferError::Range(BufferRangeError::InvalidAlignment));
        }
        let byte_len = bytes.len() as u64;
        let limit = device
            .limits()
            .max_uniform_buffer_binding_size
            .min(device.limits().max_buffer_size);
        if byte_len > limit {
            return Err(BufferError::ExceedsDeviceLimit);
        }
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Mod uniform buffer"),
            size: byte_len,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        queue.write_buffer(&buffer, 0, bytes);
        let (generation, slot) = self
            .buffers
            .insert(owner, ModUniformBuffer { buffer, byte_len })
            .expect("retained uniform buffer generation exhausted");
        Ok(mod_api::__private::built::uniform_buffer_ref(
            generation, slot,
        ))
    }

    /// Partially or fully update retained uniform buffer `handle`.
    pub fn write(
        &self,
        queue: &wgpu::Queue,
        owner: Option<&'static str>,
        handle: UniformBufferRef,
        byte_offset: u32,
        bytes: &[u8],
    ) -> Result<(), BufferError> {
        let buf = self.get_owned(owner, handle)?;
        if !byte_offset.is_multiple_of(4) || !bytes.len().is_multiple_of(4) {
            return Err(BufferError::Range(BufferRangeError::InvalidAlignment));
        }
        let end = u64::from(byte_offset)
            .checked_add(bytes.len() as u64)
            .ok_or(BufferError::Range(BufferRangeError::OutOfRange))?;
        if end > buf.byte_len {
            return Err(BufferError::Range(BufferRangeError::OutOfRange));
        }
        if !bytes.is_empty() {
            queue.write_buffer(&buf.buffer, u64::from(byte_offset), bytes);
        }
        Ok(())
    }

    /// Free `handle`'s GPU buffer and retire it (`HandleError::Stale` thereafter).
    pub fn release(
        &mut self,
        owner: Option<&'static str>,
        handle: UniformBufferRef,
    ) -> Result<(), BufferError> {
        let fields = handle.fields();
        self.buffers
            .remove(owner, fields.generation, fields.slot)
            .map_err(BufferError::Handle)?;
        Ok(())
    }

    /// Retire all retained uniform buffers (called on world close and resource reload).
    pub fn clear(&mut self) {
        self.buffers.clear();
    }

    /// Retire all retained uniform buffers owned by any mod in `disabled`.
    pub fn retire_disabled(&mut self, disabled: &BTreeSet<String>) {
        self.buffers.retire_owned_by(disabled);
    }

    /// Resolve a retained [`UniformBufferRef`] for a draw call, validating ownership, liveness,
    /// and `min_size`. Returns `(unique_id, buffer, byte_len)`.
    pub fn resolve(
        &self,
        owner: Option<&'static str>,
        handle: UniformBufferRef,
        min_size: u32,
    ) -> Result<(u64, wgpu::Buffer, u64), PipelineDrawError> {
        let buf = self
            .get_owned(owner, handle)
            .map_err(PipelineDrawError::Buffer)?;
        if buf.byte_len < u64::from(min_size) {
            return Err(PipelineDrawError::InvalidBinding);
        }
        Ok((handle.fields().generation, buf.buffer.clone(), buf.byte_len))
    }

    fn get_owned(
        &self,
        owner: Option<&'static str>,
        handle: UniformBufferRef,
    ) -> Result<&ModUniformBuffer, BufferError> {
        let fields = handle.fields();
        self.buffers
            .get(owner, fields.generation, fields.slot)
            .map_err(BufferError::Handle)
    }
}

impl super::mod_gpu::ModGpuResources {
    /// Allocate a retained GPU [`UniformBufferRef`] on this renderer's device.
    pub fn create_uniform_buffer(
        &self,
        owner: Option<&'static str>,
        bytes: &[u8],
    ) -> Result<UniformBufferRef, BufferError> {
        self.uniforms
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .create_uniform_buffer(&self.device, &self.queue, owner, bytes)
    }

    /// Update a retained [`UniformBufferRef`] starting at `byte_offset`.
    pub fn uniform_buffer_write(
        &self,
        owner: Option<&'static str>,
        buffer: UniformBufferRef,
        byte_offset: u32,
        bytes: &[u8],
    ) -> Result<(), BufferError> {
        self.uniforms
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .write(&self.queue, owner, buffer, byte_offset, bytes)
    }

    /// Free a retained [`UniformBufferRef`] and retire its handle.
    pub fn uniform_buffer_release(
        &self,
        owner: Option<&'static str>,
        buffer: UniformBufferRef,
    ) -> Result<(), BufferError> {
        self.uniforms
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .release(owner, buffer)
    }

    /// Retire all retained uniform buffers (called on world close and resource reload).
    pub fn clear_mod_uniforms(&self) {
        self.uniforms
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    /// Retire all retained uniform buffers owned by any mod in `disabled`.
    pub fn retire_disabled_mod_uniforms(&self, disabled: &BTreeSet<String>) {
        self.uniforms
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retire_disabled(disabled);
    }

    /// Resolve a retained [`UniformBufferRef`] for a draw call.
    pub fn resolve_mod_uniform_buffer(
        &self,
        owner: Option<&'static str>,
        handle: UniformBufferRef,
        min_size: u32,
    ) -> Result<(u64, wgpu::Buffer, u64), PipelineDrawError> {
        self.uniforms
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .resolve(owner, handle, min_size)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mod_api::HandleError;

    #[test]
    #[ignore = "daily"]
    fn a_stale_or_foreign_uniform_handle_gives_the_nested_handle_error() {
        let _gpu = crate::gfx::test_gpu::lock();
        let Some((_, device, queue)) = crate::gfx::test_gpu::optional_device() else {
            return;
        };
        let mut buffers = ModUniformBuffers::default();
        let handle = buffers
            .create_uniform_buffer(&device, &queue, Some("owner"), &[0; 16])
            .unwrap();
        assert_eq!(
            buffers.write(&queue, Some("other"), handle, 0, &[0; 4]),
            Err(BufferError::Handle(HandleError::NotOwned))
        );
        buffers.release(Some("owner"), handle).unwrap();
        assert_eq!(
            buffers.release(Some("owner"), handle),
            Err(BufferError::Handle(HandleError::Stale))
        );
    }
}
