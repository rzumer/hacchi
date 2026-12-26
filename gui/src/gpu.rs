//! The shaders and the textures of the passes that hacchi draws through wgpu, apart from those of egui.

use bytemuck::Pod;
use wgpu::{BindingResource, TextureFormat, TextureUsages, TextureView};

/// The format of the textures that hold light, in floating point, since it can be brighter than the white of the host
/// and fades to levels that 8 bits cannot tell apart.
pub const LIGHT_FORMAT: TextureFormat = TextureFormat::Rgba16Float;

/// A pipeline, which draws a triangle that covers its targets with a fragment shader, and the uniforms of that shader.
pub struct Program {
    pipeline: wgpu::RenderPipeline,
    uniforms: wgpu::Buffer,
}

impl Program {
    /// Compiles the fragment shader whose source and type of uniforms are given, to draw in targets of the given
    /// formats.
    pub fn new<U: Pod>(device: &wgpu::Device, source: &str, formats: &[TextureFormat]) -> Self {
        let source = format!("{}\n{source}", include_str!("triangle.wgsl"));
        let descriptor = wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(source.into()),
        };
        // By default, wgpu counts the iterations of each loop to stop those that would never end, which makes a tube
        // take up to 1.4 times as long to draw on an integrated graphics card.
        let checks = wgpu::ShaderRuntimeChecks {
            force_loop_bounding: false,
            ..wgpu::ShaderRuntimeChecks::checked()
        };
        // SAFETY: all the loops of the shaders count up to a bound that they do not change.
        let module = unsafe { device.create_shader_module_trusted(descriptor, checks) };
        let targets: Vec<_> = formats.iter().map(|format| Some((*format).into())).collect();
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: None,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: None,
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        });
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: size_of::<U>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self { pipeline, uniforms }
    }

    /// Writes the uniforms of the shader, and returns the bindings of these and of the given resources, in the order of
    /// their numbers in the shader. All draws of a submission use the uniforms that were written last.
    pub fn bind(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        uniforms: &impl Pod,
        resources: &[BindingResource],
    ) -> wgpu::BindGroup {
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(uniforms));
        let resources = [self.uniforms.as_entire_binding()].into_iter().chain(resources.to_vec());
        let entries: Vec<_> = (0..)
            .zip(resources)
            .map(|(binding, resource)| wgpu::BindGroupEntry { binding, resource })
            .collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.pipeline.get_bind_group_layout(0),
            entries: &entries,
        })
    }

    /// Draws in the given textures.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        bindings: &wgpu::BindGroup,
        targets: &[&TextureView],
    ) {
        self.draw_in(&mut begin_pass(encoder, targets), bindings);
    }

    /// Draws in the viewport of a pass that has begun.
    pub fn draw_in(&self, pass: &mut wgpu::RenderPass, bindings: &wgpu::BindGroup) {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, bindings, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// Begins a pass that draws in the given textures, which it clears first.
pub fn begin_pass<'a>(
    encoder: &'a mut wgpu::CommandEncoder,
    targets: &[&TextureView],
) -> wgpu::RenderPass<'a> {
    let attachments: Vec<_> = targets
        .iter()
        .map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: Default::default(),
            })
        })
        .collect();
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        color_attachments: &attachments,
        ..Default::default()
    })
}

/// Creates a black texture that the shaders can read, and that can be used as given besides.
pub fn create_texture(
    device: &wgpu::Device,
    [width, height]: [u32; 2],
    format: TextureFormat,
    usage: TextureUsages,
) -> TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: None,
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: usage | TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    texture.create_view(&Default::default())
}

/// Creates a black texture that a pass can draw light in.
pub fn create_target(device: &wgpu::Device, size: [u32; 2]) -> TextureView {
    create_texture(device, size, LIGHT_FORMAT, TextureUsages::RENDER_ATTACHMENT)
}

/// Replaces all the texels of a texture with those that are given, row by row.
pub fn write_texture(queue: &wgpu::Queue, texture: &TextureView, texels: &[u8]) {
    let texture = texture.texture();
    let layout = wgpu::TexelCopyBufferLayout {
        offset: 0,
        bytes_per_row: Some(texels.len() as u32 / texture.height()),
        rows_per_image: None,
    };
    queue.write_texture(texture.as_image_copy(), texels, layout, texture.size());
}

#[cfg(test)]
pub mod tests {
    use egui_wgpu::RenderState;

    /// Returns the state of a backend that checks all that a graphics card would be told to do, but draws nothing.
    pub fn create_state() -> RenderState {
        let mut setup = egui_wgpu::WgpuSetupCreateNew::without_display_handle();
        setup.instance_descriptor.backends = wgpu::Backends::NOOP;
        setup.instance_descriptor.backend_options.noop.enable = true;
        let wgpu_setup = egui_wgpu::WgpuSetup::CreateNew(setup);
        let instance = pollster::block_on(wgpu_setup.new_instance());
        let configuration = egui_wgpu::WgpuConfiguration { wgpu_setup, ..Default::default() };
        let state = RenderState::create(&configuration, &instance, None, Default::default());
        pollster::block_on(state).unwrap()
    }
}
