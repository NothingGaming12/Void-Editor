# Build-time fix for whisper.cpp's Vulkan shaders (void-captions, default
# features). Remove it when whisper-rs-sys ships a whisper.cpp whose
# ggml/src/ggml-vulkan/vulkan-shaders/rte.glsl has an include guard; this file
# then prints a note saying so.
#
# The problem: copy_to_quant.comp includes rte.glsl and then
# generic_binary_head.glsl, which includes it again, so the set_rows_*_rte
# shaders declare `spirv_execution_mode(... RoundingModeRTE ...)` twice.
# glslang/SPIRV-Tools up to 2026.4 merge the duplicate; 2026.5 rejects the
# shader. ggml's shader generator prints the error, skips the shader and goes
# on, and the editor then fails to link (`undefined symbol:
# set_rows_f32_i32_rte_data` and 15 more).
#
# How it runs: .cargo/config.toml sets CMAKE_PROJECT_ggml_INCLUDE to this
# file. whisper-rs-sys passes every CMAKE_* environment variable to CMake as a
# -D definition, and CMake includes the file right after `project("ggml")`.
# It adds an include guard to rte.glsl in whisper-rs-sys's private copy of the
# sources (OUT_DIR/whisper.cpp), never the copy in Cargo's registry. Plain
# CMake, so it works the same on Linux and Windows. Idempotent.
set(_void_rte "${CMAKE_CURRENT_SOURCE_DIR}/src/ggml-vulkan/vulkan-shaders/rte.glsl")
if(NOT EXISTS "${_void_rte}")
  message(STATUS "void-editor: ${_void_rte} not found; the rte.glsl fix is not needed any more")
elseif(NOT CMAKE_CURRENT_SOURCE_DIR MATCHES "/out/whisper\\.cpp/ggml$")
  message(STATUS "void-editor: not patching rte.glsl outside whisper-rs-sys's build copy (${CMAKE_CURRENT_SOURCE_DIR})")
else()
  file(READ "${_void_rte}" _void_src)
  if(_void_src MATCHES "VOID_EDITOR_RTE_GLSL")
    # Patched by an earlier configure of this build directory.
  elseif(_void_src MATCHES "#ifndef|#pragma once")
    message(STATUS "void-editor: rte.glsl has its own include guard now; remove packaging/whisper/ggml-vulkan-shaders.cmake")
  elseif(_void_src MATCHES "spirv_execution_mode")
    file(WRITE "${_void_rte}" "#ifndef VOID_EDITOR_RTE_GLSL\n#define VOID_EDITOR_RTE_GLSL\n${_void_src}#endif // VOID_EDITOR_RTE_GLSL\n")
    message(STATUS "void-editor: added an include guard to ${_void_rte}")
  endif()
endif()
