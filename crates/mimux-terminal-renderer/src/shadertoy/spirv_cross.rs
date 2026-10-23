//! SPIR-V to GLSL 430 through SPIRV-Cross's C interface, with the options of Ghostty 1.3.1's
//! `glslFromSpv`, and the reflection that tells whether a shader animates.

use std::{
    ffi::{CStr, c_char},
    ptr,
};

use super::CustomShaderError;

/// The GLSL version Ghostty's OpenGL renderer asks SPIRV-Cross for.
const GLSL_VERSION: u32 = 430;
/// The prelude's uniform block.
const GLOBALS_BLOCK: &CStr = c"Globals";
/// Indices in the prelude's `Globals` block of the members that change on every frame of an
/// animation: `iTime`, `iTimeDelta`, and `iFrame`. Ghostty never updates `iDate`, `iMouse`, or
/// `iChannelTime`.
const ANIMATED_MEMBERS: [u32; 3] = [1, 2, 4];

/// GLSL 430 source and whether it reads a member that changes on every frame.
pub(super) struct CrossCompiled {
    pub(super) glsl: String,
    pub(super) animated: bool,
}

/// Converts SPIR-V `words` to GLSL 430.
pub(super) fn glsl_from_spirv(words: &[u32]) -> Result<CrossCompiled, CustomShaderError> {
    let context = Context::new()?;
    let compiler = context.compiler(words)?;
    let animated = context.reads_any_member(compiler, &ANIMATED_MEMBERS)?;
    let glsl = context.compile(compiler)?;
    Ok(CrossCompiled { glsl, animated })
}

/// A SPIRV-Cross context, which owns every object created through it.
struct Context(spirv_cross_sys::spvc_context);

impl Context {
    fn new() -> Result<Self, CustomShaderError> {
        let mut context = ptr::null_mut();
        // SAFETY: the out pointer is valid; a created context is destroyed by `Drop`.
        let result = unsafe { spirv_cross_sys::spvc_context_create(&raw mut context) };
        if result != spirv_cross_sys::spvc_result::SPVC_SUCCESS || context.is_null() {
            return Err(CustomShaderError::SpirvCross(
                "creating a SPIRV-Cross context failed".to_owned(),
            ));
        }
        Ok(Self(context))
    }

    /// A GLSL compiler for `words`, owned by the context.
    fn compiler(&self, words: &[u32]) -> Result<spirv_cross_sys::spvc_compiler, CustomShaderError> {
        let words: &[spirv_cross_sys::SpvId] = bytemuck::cast_slice(words);
        let mut ir = ptr::null_mut();
        let mut compiler = ptr::null_mut();
        // SAFETY: the context is live, `words` stays valid during parsing, and the out pointers
        // are valid. The compiler takes ownership of the parsed IR.
        unsafe {
            self.check(spirv_cross_sys::spvc_context_parse_spirv(
                self.0,
                words.as_ptr(),
                words.len(),
                &raw mut ir,
            ))?;
            self.check(spirv_cross_sys::spvc_context_create_compiler(
                self.0,
                spirv_cross_sys::CompilerBackend::Glsl,
                ir,
                spirv_cross_sys::spvc_capture_mode::TakeOwnership,
                &raw mut compiler,
            ))?;
        }
        Ok(compiler)
    }

    /// Whether the shader statically reads any of `members` of the prelude's uniform block.
    fn reads_any_member(
        &self,
        compiler: spirv_cross_sys::spvc_compiler,
        members: &[u32],
    ) -> Result<bool, CustomShaderError> {
        let mut resources = ptr::null_mut();
        let mut list = ptr::null();
        let mut count = 0;
        // SAFETY: the compiler belongs to this live context; the resource list stays owned by
        // the context and valid while it is read.
        unsafe {
            self.check(spirv_cross_sys::spvc_compiler_create_shader_resources(
                compiler,
                &raw mut resources,
            ))?;
            self.check(spirv_cross_sys::spvc_resources_get_resource_list_for_type(
                resources,
                spirv_cross_sys::ResourceType::UniformBuffer,
                &raw mut list,
                &raw mut count,
            ))?;
            let blocks = if list.is_null() {
                &[]
            } else {
                std::slice::from_raw_parts(list, count)
            };
            for block in blocks {
                if block.name.is_null() || CStr::from_ptr(block.name) != GLOBALS_BLOCK {
                    continue;
                }
                let mut ranges = ptr::null();
                let mut range_count = 0;
                self.check(spirv_cross_sys::spvc_compiler_get_active_buffer_ranges(
                    compiler,
                    block.id,
                    &raw mut ranges,
                    &raw mut range_count,
                ))?;
                if ranges.is_null() {
                    return Ok(false);
                }
                return Ok(std::slice::from_raw_parts(ranges, range_count)
                    .iter()
                    .any(|range| members.contains(&range.index)));
            }
        }
        // A shader that reads no uniform may lose the block entirely.
        Ok(false)
    }

    fn compile(
        &self,
        compiler: spirv_cross_sys::spvc_compiler,
    ) -> Result<String, CustomShaderError> {
        let mut options = ptr::null_mut();
        let mut source: *const c_char = ptr::null();
        // SAFETY: the compiler belongs to this live context; the compiled source is owned by the
        // context and copied before it is destroyed.
        unsafe {
            self.check(spirv_cross_sys::spvc_compiler_create_compiler_options(
                compiler,
                &raw mut options,
            ))?;
            self.check(spirv_cross_sys::spvc_compiler_options_set_uint(
                options,
                spirv_cross_sys::spvc_compiler_option::SPVC_COMPILER_OPTION_GLSL_VERSION,
                GLSL_VERSION,
            ))?;
            self.check(spirv_cross_sys::spvc_compiler_install_compiler_options(
                compiler, options,
            ))?;
            self.check(spirv_cross_sys::spvc_compiler_compile(
                compiler,
                &raw mut source,
            ))?;
            if source.is_null() {
                return Err(CustomShaderError::SpirvCross(
                    "SPIRV-Cross produced no source".to_owned(),
                ));
            }
            Ok(CStr::from_ptr(source).to_string_lossy().into_owned())
        }
    }

    /// Maps a failed call to the context's last error.
    fn check(&self, result: spirv_cross_sys::spvc_result) -> Result<(), CustomShaderError> {
        if result == spirv_cross_sys::spvc_result::SPVC_SUCCESS {
            return Ok(());
        }
        // SAFETY: the context is live; its last error is a NUL-terminated string it owns.
        let message = unsafe {
            let message = spirv_cross_sys::spvc_context_get_last_error_string(self.0);
            if message.is_null() {
                format!("{result:?}")
            } else {
                CStr::from_ptr(message).to_string_lossy().into_owned()
            }
        };
        Err(CustomShaderError::SpirvCross(message))
    }
}

impl Drop for Context {
    fn drop(&mut self) {
        // SAFETY: the context was created by SPIRV-Cross and is destroyed once, freeing every
        // object created through it.
        unsafe { spirv_cross_sys::spvc_context_destroy(self.0) };
    }
}

/// The name and byte offset of every member of the prelude's uniform block in `words`.
#[cfg(test)]
pub(super) fn globals_layout(words: &[u32]) -> Result<Vec<(String, u32)>, CustomShaderError> {
    let context = Context::new()?;
    let compiler = context.compiler(words)?;
    let mut resources = ptr::null_mut();
    let mut list = ptr::null();
    let mut count = 0;
    // SAFETY: as in `Context::reads_any_member`; type handles and names are owned by the
    // context and read while it is live.
    unsafe {
        context.check(spirv_cross_sys::spvc_compiler_create_shader_resources(
            compiler,
            &raw mut resources,
        ))?;
        context.check(spirv_cross_sys::spvc_resources_get_resource_list_for_type(
            resources,
            spirv_cross_sys::ResourceType::UniformBuffer,
            &raw mut list,
            &raw mut count,
        ))?;
        let block = std::slice::from_raw_parts(list, count)
            .iter()
            .find(|block| CStr::from_ptr(block.name) == GLOBALS_BLOCK)
            .ok_or_else(|| CustomShaderError::SpirvCross("no Globals block".to_owned()))?;
        let block_type =
            spirv_cross_sys::spvc_compiler_get_type_handle(compiler, block.base_type_id);
        let members = spirv_cross_sys::spvc_type_get_num_member_types(block_type);
        let mut layout = Vec::new();
        for index in 0..members {
            let mut offset = 0;
            context.check(spirv_cross_sys::spvc_compiler_type_struct_member_offset(
                compiler,
                block_type,
                index,
                &raw mut offset,
            ))?;
            let name =
                spirv_cross_sys::spvc_compiler_get_member_name(compiler, block.base_type_id, index);
            layout.push((CStr::from_ptr(name).to_string_lossy().into_owned(), offset));
        }
        Ok(layout)
    }
}
