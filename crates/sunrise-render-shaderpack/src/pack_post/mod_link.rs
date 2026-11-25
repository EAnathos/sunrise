//! Linking a mod's own vertex stage to a shader pack's fragment stage
//! ([`ModProgramMode::ModVertexPackFragment`](super::mod_pack::ModProgramMode)).
//!
//! The pack's fragment stage reads the varyings its own vertex stage writes. The mod's vertex
//! stage replaces that one, so it must write every varying the fragment stage reads, with the
//! same type and interpolation. Anything else leaves the slot unbound (the mod's own shaders
//! draw), and never panics.

use super::mod_pack::MOD_SET_BASE;

/// One user-defined stage input or output: its location, type, interpolation and sampling.
type Varying = (u32, naga::TypeInner, naga::Interpolation, naga::Sampling);

fn varyings(
    module: &naga::Module,
    ty: naga::Handle<naga::Type>,
    binding: Option<&naga::Binding>,
    out: &mut Vec<Varying>,
) {
    match binding {
        Some(naga::Binding::Location {
            location,
            interpolation,
            sampling,
            ..
        }) => out.push((
            *location,
            module.types[ty].inner.clone(),
            interpolation.unwrap_or(naga::Interpolation::Perspective),
            sampling.unwrap_or(naga::Sampling::Center),
        )),
        Some(_) => {}
        None => {
            if let naga::TypeInner::Struct { members, .. } = &module.types[ty].inner {
                for member in members {
                    varyings(module, member.ty, member.binding.as_ref(), out);
                }
            }
        }
    }
}

/// The mod's vertex stage `vertex` made ready to run beside `pack_fragment`: its entry point
/// named `main`, its frame uniforms moved to bind group [`MOD_SET_BASE`] and its own set 1 (when
/// `has_set1`) to the one after. Fails with the reason when the stages' interface differs, the
/// vertex stage uses something a pack pass has no place for, or the bind groups would go over
/// `max_bind_groups`.
pub fn link_vertex_stage(
    vertex: &naga::Module,
    pack_fragment: &naga::Module,
    has_set1: bool,
    max_bind_groups: u32,
) -> Result<naga::Module, String> {
    let needed = MOD_SET_BASE + 1 + u32::from(has_set1);
    if needed > max_bind_groups {
        return Err(format!(
            "its bind groups after the pack's would number {needed}, over this device's limit of {max_bind_groups}"
        ));
    }
    let Some(vertex_entry) = vertex
        .entry_points
        .iter()
        .find(|e| e.stage == naga::ShaderStage::Vertex)
    else {
        return Err("the mod's shader has no vertex entry point".into());
    };
    let Some(fragment_entry) = pack_fragment
        .entry_points
        .iter()
        .find(|e| e.stage == naga::ShaderStage::Fragment)
    else {
        return Err("the pack's program has no fragment entry point".into());
    };
    let mut outputs = Vec::new();
    if let Some(result) = &vertex_entry.function.result {
        varyings(vertex, result.ty, result.binding.as_ref(), &mut outputs);
    }
    let mut inputs = Vec::new();
    for argument in &fragment_entry.function.arguments {
        varyings(
            pack_fragment,
            argument.ty,
            argument.binding.as_ref(),
            &mut inputs,
        );
    }
    for (location, ty, interpolation, sampling) in &inputs {
        match outputs.iter().find(|o| o.0 == *location) {
            None => {
                return Err(format!(
                    "the pack reads varying location {location}, which the mod's vertex stage does not write"
                ));
            }
            Some(output)
                if output.1 != *ty || output.2 != *interpolation || output.3 != *sampling =>
            {
                return Err(format!(
                    "varying location {location} differs between the mod's vertex stage and the pack's fragment stage"
                ));
            }
            Some(_) => {}
        }
    }
    let mut linked = vertex.clone();
    linked
        .entry_points
        .retain(|e| e.stage == naga::ShaderStage::Vertex);
    for entry in &mut linked.entry_points {
        entry.name = "main".to_owned();
    }
    for (_, global) in linked.global_variables.iter_mut() {
        match &mut global.binding {
            Some(binding) => {
                binding.group = match binding.group {
                    0 => MOD_SET_BASE,
                    1 if has_set1 => MOD_SET_BASE + 1,
                    group => {
                        return Err(format!(
                            "the mod's vertex stage binds group {group}, which has no layout in a pack pass"
                        ));
                    }
                };
            }
            None => {
                if !matches!(
                    global.space,
                    naga::AddressSpace::Private | naga::AddressSpace::WorkGroup
                ) {
                    return Err(
                        "the mod's vertex stage uses a global a pack pass cannot bind (push constants)"
                            .into(),
                    );
                }
            }
        }
    }
    Ok(linked)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn module(source: &str) -> naga::Module {
        naga::front::wgsl::parse_str(source).expect("test WGSL parses")
    }

    const VERTEX: &str = "
        struct Out {
            @builtin(position) position: vec4<f32>,
            @location(0) color: vec4<f32>,
            @location(1) uv: vec2<f32>,
        };
        struct Globals { scale: vec4<f32> };
        @group(0) @binding(0) var<uniform> globals: Globals;
        @group(1) @binding(0) var<uniform> own: Globals;
        @vertex fn vs(@location(0) p: vec3<f32>) -> Out {
            var o: Out;
            o.position = vec4<f32>(p, 1.0) * globals.scale * own.scale;
            o.color = vec4<f32>(1.0);
            o.uv = p.xy;
            return o;
        }";

    fn fragment(inputs: &str) -> naga::Module {
        module(&format!(
            "@fragment fn fs({inputs}) -> @location(0) vec4<f32> {{ return vec4<f32>(1.0); }}"
        ))
    }

    #[test]
    fn a_matching_interface_links_and_moves_the_mods_sets_after_the_packs() {
        let linked = link_vertex_stage(
            &module(VERTEX),
            &fragment("@location(0) color: vec4<f32>, @location(1) uv: vec2<f32>"),
            true,
            8,
        )
        .expect("links");
        let mut groups: Vec<u32> = linked
            .global_variables
            .iter()
            .filter_map(|(_, g)| g.binding.as_ref().map(|b| b.group))
            .collect();
        groups.sort_unstable();
        assert_eq!(groups, [MOD_SET_BASE, MOD_SET_BASE + 1]);
        assert_eq!(linked.entry_points.len(), 1);
        assert_eq!(linked.entry_points[0].name, "main");
    }

    #[test]
    fn an_extra_vertex_output_is_fine_but_a_missing_or_mistyped_one_is_refused() {
        assert!(
            link_vertex_stage(
                &module(VERTEX),
                &fragment("@location(0) color: vec4<f32>"),
                true,
                8
            )
            .is_ok()
        );
        let missing = link_vertex_stage(
            &module(VERTEX),
            &fragment("@location(2) normal: vec3<f32>"),
            true,
            8,
        );
        assert!(missing.unwrap_err().contains("location 2"));
        let mistyped = link_vertex_stage(
            &module(VERTEX),
            &fragment("@location(1) uv: vec3<f32>"),
            true,
            8,
        );
        assert!(mistyped.unwrap_err().contains("location 1"));
    }

    #[test]
    fn bind_groups_over_the_device_limit_are_refused() {
        let fragment = fragment("@location(0) color: vec4<f32>");
        assert!(link_vertex_stage(&module(VERTEX), &fragment, true, 7).is_err());
        assert!(link_vertex_stage(&module(VERTEX), &fragment, true, 8).is_ok());
    }

    #[test]
    fn a_set_the_mod_did_not_declare_is_refused() {
        let fragment = fragment("@location(0) color: vec4<f32>");
        let error = link_vertex_stage(&module(VERTEX), &fragment, false, 8).unwrap_err();
        assert!(error.contains("group 1"));
    }
}
