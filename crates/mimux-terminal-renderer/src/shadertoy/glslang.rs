//! GLSL to SPIR-V through glslang's C interface, with the inputs and link rules of Ghostty
//! 1.4.0's `spirvFromGlsl`.

use std::{
    ffi::{CStr, c_char},
    ptr::{self, NonNull},
    sync::OnceLock,
};

use super::{CustomShaderError, GlslangStep};

/// glslang keeps process-wide tables that must be built once before any compilation.
static PROCESS_INITIALIZED: OnceLock<bool> = OnceLock::new();

/// Compiles the fragment shader `source` for Vulkan 1.2 into SPIR-V 1.5 words.
pub(super) fn spirv_from_glsl(source: &CStr) -> Result<Vec<u32>, CustomShaderError> {
    // SAFETY: initialization takes no arguments and runs once for the process.
    let initialized = *PROCESS_INITIALIZED
        .get_or_init(|| unsafe { glslang_sys::glslang_initialize_process() } != 0);
    if !initialized {
        return Err(CustomShaderError::GlslangUnavailable);
    }
    // glslang keeps the address of `input.code` from creation until parsing, so the input stays
    // in place until the shader is gone.
    let input = glslang_sys::glslang_input_t {
        language: glslang_sys::glslang_source_t::GLSL,
        stage: glslang_sys::glslang_stage_t::Fragment,
        client: glslang_sys::glslang_client_t::Vulkan,
        client_version: glslang_sys::glslang_target_client_version_t::Vulkan1_2,
        target_language: glslang_sys::glslang_target_language_t::SPIRV,
        target_language_version: glslang_sys::glslang_target_language_version_t::SPIRV1_5,
        code: source.as_ptr(),
        default_version: 100,
        default_profile: glslang_sys::glslang_profile_t::None,
        force_default_version_and_profile: 0,
        forward_compatible: 0,
        messages: glslang_sys::glslang_messages_t::DEFAULT,
        resource: default_resource(),
        callbacks: glslang_sys::glsl_include_callbacks_t {
            include_system: None,
            include_local: None,
            free_include_result: None,
        },
        callbacks_ctx: ptr::null_mut(),
    };
    let shader = Shader::new(&input)?;
    // SAFETY: the shader was created from `input`, which outlives it.
    if unsafe { glslang_sys::glslang_shader_preprocess(shader.0.as_ptr(), &raw const input) } == 0 {
        return Err(shader.error(GlslangStep::Preprocess));
    }
    // SAFETY: as above.
    if unsafe { glslang_sys::glslang_shader_parse(shader.0.as_ptr(), &raw const input) } == 0 {
        return Err(shader.error(GlslangStep::Parse));
    }
    let program = Program::new()?;
    // SAFETY: both handles are live; the program only references the shader, which it does not
    // outlive because it is declared later and so dropped first.
    unsafe { glslang_sys::glslang_program_add_shader(program.0.as_ptr(), shader.0.as_ptr()) };
    let messages =
        glslang_sys::glslang_messages_t::SPV_RULES | glslang_sys::glslang_messages_t::VULKAN_RULES;
    // SAFETY: the program holds a parsed shader.
    if unsafe { glslang_sys::glslang_program_link(program.0.as_ptr(), messages.0) } == 0 {
        return Err(program.error());
    }
    // SAFETY: the program linked a fragment stage; the words stay owned by the program, which
    // is live while they are copied.
    unsafe {
        glslang_sys::glslang_program_SPIRV_generate(
            program.0.as_ptr(),
            glslang_sys::glslang_stage_t::Fragment,
        );
        let length = glslang_sys::glslang_program_SPIRV_get_size(program.0.as_ptr());
        let words = glslang_sys::glslang_program_SPIRV_get_ptr(program.0.as_ptr());
        if words.is_null() {
            return Ok(Vec::new());
        }
        Ok(std::slice::from_raw_parts(words, length).to_vec())
    }
}

/// glslang's default resource limits, which Ghostty passes through `glslang_default_resource`.
static RESOURCE_LIMITS: glslang::limits::ResourceLimits = glslang::limits::DEFAULT_LIMITS;

// `ResourceLimits` is a `repr(transparent)` wrapper of the raw resource struct.
const _: () = assert!(
    size_of::<glslang::limits::ResourceLimits>() == size_of::<glslang_sys::glslang_resource_t>()
        && align_of::<glslang::limits::ResourceLimits>()
            == align_of::<glslang_sys::glslang_resource_t>()
);

fn default_resource() -> *const glslang_sys::glslang_resource_t {
    std::ptr::from_ref(&RESOURCE_LIMITS).cast()
}

struct Shader(NonNull<glslang_sys::glslang_shader_t>);

impl Shader {
    fn new(input: &glslang_sys::glslang_input_t) -> Result<Self, CustomShaderError> {
        // SAFETY: every pointer in `input` is valid for the duration of the compilation.
        NonNull::new(unsafe { glslang_sys::glslang_shader_create(input) })
            .map(Self)
            .ok_or(CustomShaderError::GlslangUnavailable)
    }

    fn error(&self, step: GlslangStep) -> CustomShaderError {
        // SAFETY: the shader is live and its logs are NUL-terminated strings it owns.
        let (log, debug_log) = unsafe {
            (
                text(glslang_sys::glslang_shader_get_info_log(self.0.as_ptr())),
                text(glslang_sys::glslang_shader_get_info_debug_log(
                    self.0.as_ptr(),
                )),
            )
        };
        CustomShaderError::Glslang {
            step,
            log: join_logs(log, &debug_log),
        }
    }
}

impl Drop for Shader {
    fn drop(&mut self) {
        // SAFETY: the shader was created by glslang and is deleted once.
        unsafe { glslang_sys::glslang_shader_delete(self.0.as_ptr()) };
    }
}

struct Program(NonNull<glslang_sys::glslang_program_t>);

impl Program {
    fn new() -> Result<Self, CustomShaderError> {
        // SAFETY: creating a program takes no arguments.
        NonNull::new(unsafe { glslang_sys::glslang_program_create() })
            .map(Self)
            .ok_or(CustomShaderError::GlslangUnavailable)
    }

    fn error(&self) -> CustomShaderError {
        // SAFETY: the program is live and its logs are NUL-terminated strings it owns.
        let (log, debug_log) = unsafe {
            (
                text(glslang_sys::glslang_program_get_info_log(self.0.as_ptr())),
                text(glslang_sys::glslang_program_get_info_debug_log(
                    self.0.as_ptr(),
                )),
            )
        };
        CustomShaderError::Glslang {
            step: GlslangStep::Link,
            log: join_logs(log, &debug_log),
        }
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        // SAFETY: the program was created by glslang and is deleted once.
        unsafe { glslang_sys::glslang_program_delete(self.0.as_ptr()) };
    }
}

/// A log glslang returned, which may quote stray bytes of the source and so is not always UTF-8.
///
/// # Safety
///
/// `log` is null or a NUL-terminated string that stays valid during the call.
unsafe fn text(log: *const c_char) -> String {
    if log.is_null() {
        return String::new();
    }
    // SAFETY: guaranteed by the caller.
    unsafe { CStr::from_ptr(log) }
        .to_string_lossy()
        .trim_end()
        .to_owned()
}

fn join_logs(mut log: String, debug_log: &str) -> String {
    if !debug_log.is_empty() {
        if !log.is_empty() {
            log.push('\n');
        }
        log.push_str(debug_log);
    }
    log
}
