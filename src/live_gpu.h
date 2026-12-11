// live_gpu.h - GPU Face on the GPU (EXPERIMENTAL, branch exp-live-face): the head drawn with OpenGL
// ES 3 the way the desktop CHIMERA draws its anatomy view (src/ui/render/vector.ts upstream):
//   * every line is a beam added to the picture ("lighter"), round caps and joins, antialiased;
//   * a hot line adds a whitish core (its colour mixed 55 % toward white, 0.42 x as wide) laid over
//     the picture ("source-over"), not added;
//   * lines kept inside the tongue (its fibres) are clipped to the tongue's outline (stencil);
//   * then the glow: the picture shrunk 4 x, blurred (sigma 2 px, so 0.5 px there), and laid back
//     over the picture with "screen" at 0.75.
// The picture is read back into `pic` (XRGB, 0 = the canvas's black) for Screen to copy onto the
// display, only the rows and columns a frame changed.
//
// Nothing is linked: libEGL.so.1 and libGLESv2.so.2 are opened when the renderer starts (MPC OS 3.10
// ships Mesa: panfrost for the 32-bit models' Mali-T760, panthor for the 64-bit models' Mali-G610).
// If they are missing, or Mesa offers only a software renderer, init() fails and GPU Face draws on
// the CPU (Raster) instead.
//
// A line is drawn one instance per segment. Neighbouring segments of one line overlap at the joint,
// and an added beam must not get brighter there, so each segment adds only what its own coverage
// adds to the coverage of the line's earlier segments that can reach the same pixel (the three
// before it, and for the last three of a closed line the first three too): the sum over a line is
// then its largest coverage, as one stroke.
#pragma once
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <string>
#include <type_traits>
#include <algorithm>
#include <vector>
#include "live_font.h"
#if defined(__linux__)
#include <dlfcn.h>
#include <fcntl.h>
#include <unistd.h>
#endif

namespace lf {

#if defined(__linux__)

// ---- the few EGL / GLES 3 names used (no headers: the plugin builds without them) -----------------
namespace gl {
typedef void* EGLDisplay; typedef void* EGLContext; typedef void* EGLConfig; typedef void* EGLSurface;
typedef int32_t EGLint; typedef unsigned int EGLBoolean; typedef unsigned int EGLenum;
enum : EGLint
{
    EGL_NONE = 0x3038, EGL_RENDERABLE_TYPE = 0x3040, EGL_SURFACE_TYPE = 0x3033, EGL_OPENGL_ES3_BIT = 0x40,
    EGL_CONTEXT_MAJOR_VERSION = 0x3098, EGL_CONTEXT_MINOR_VERSION = 0x30FB, EGL_RED_SIZE = 0x3024,
    EGL_EXTENSIONS = 0x3055, EGL_VENDOR = 0x3053
};
constexpr EGLenum EGL_OPENGL_ES_API = 0x30A0, EGL_PLATFORM_SURFACELESS_MESA = 0x31DD, EGL_PLATFORM_GBM_KHR = 0x31D7;
typedef unsigned int GLenum; typedef unsigned int GLuint; typedef int GLint; typedef int GLsizei;
typedef unsigned char GLboolean; typedef float GLfloat; typedef unsigned int GLbitfield; typedef char GLchar;
typedef intptr_t GLintptr; typedef intptr_t GLsizeiptr;
enum : GLenum
{
    GL_VENDOR = 0x1F00, GL_RENDERER = 0x1F01, GL_VERSION = 0x1F02,
    GL_FRAGMENT_SHADER = 0x8B30, GL_VERTEX_SHADER = 0x8B31, GL_COMPILE_STATUS = 0x8B81, GL_LINK_STATUS = 0x8B82,
    GL_ARRAY_BUFFER = 0x8892, GL_STATIC_DRAW = 0x88E4, GL_STREAM_DRAW = 0x88E0, GL_FLOAT = 0x1406,
    GL_TRIANGLE_STRIP = 0x0005, GL_TRIANGLE_FAN = 0x0006, GL_TRIANGLES = 0x0004,
    GL_TEXTURE_2D = 0x0DE1, GL_RGBA = 0x1908, GL_RGBA8 = 0x8058, GL_UNSIGNED_BYTE = 0x1401,
    GL_TEXTURE_MIN_FILTER = 0x2801, GL_TEXTURE_MAG_FILTER = 0x2800, GL_TEXTURE_WRAP_S = 0x2802, GL_TEXTURE_WRAP_T = 0x2803,
    GL_NEAREST = 0x2600, GL_LINEAR = 0x2601, GL_CLAMP_TO_EDGE = 0x812F, GL_TEXTURE0 = 0x84C0,
    GL_FRAMEBUFFER = 0x8D40, GL_RENDERBUFFER = 0x8D41, GL_COLOR_ATTACHMENT0 = 0x8CE0, GL_STENCIL_ATTACHMENT = 0x8D20,
    GL_DEPTH_STENCIL_ATTACHMENT = 0x821A, GL_DEPTH24_STENCIL8 = 0x88F0, GL_FRAMEBUFFER_COMPLETE = 0x8CD5,
    GL_COLOR_BUFFER_BIT = 0x4000, GL_STENCIL_BUFFER_BIT = 0x0400, GL_DEPTH_BUFFER_BIT = 0x0100,
    GL_BLEND = 0x0BE2, GL_STENCIL_TEST = 0x0B90, GL_SCISSOR_TEST = 0x0C11, GL_DEPTH_TEST = 0x0B71, GL_DITHER = 0x0BD0,
    GL_ONE = 1, GL_ZERO = 0, GL_ONE_MINUS_SRC_ALPHA = 0x0303, GL_FUNC_ADD = 0x8006, GL_MAX = 0x8008,
    GL_ALWAYS = 0x0207, GL_EQUAL = 0x0202, GL_KEEP = 0x1E00, GL_INVERT = 0x150A,
    GL_PACK_ALIGNMENT = 0x0D05, GL_PACK_ROW_LENGTH = 0x0D02, GL_FALSE = 0, GL_TRUE = 1,
    GL_R8 = 0x8229, GL_RED = 0x1903, GL_UNPACK_ALIGNMENT = 0x0CF5
};
} // namespace gl

struct GlFns
{
    // EGL
    void* (*eglGetProcAddress)(const char*) = nullptr;
    gl::EGLDisplay (*eglGetPlatformDisplay)(gl::EGLenum, void*, const intptr_t*) = nullptr;
    gl::EGLDisplay (*eglGetPlatformDisplayEXT)(gl::EGLenum, void*, const gl::EGLint*) = nullptr;
    gl::EGLBoolean (*eglInitialize)(gl::EGLDisplay, gl::EGLint*, gl::EGLint*) = nullptr;
    gl::EGLBoolean (*eglTerminate)(gl::EGLDisplay) = nullptr;
    gl::EGLBoolean (*eglBindAPI)(gl::EGLenum) = nullptr;
    gl::EGLBoolean (*eglChooseConfig)(gl::EGLDisplay, const gl::EGLint*, gl::EGLConfig*, gl::EGLint, gl::EGLint*) = nullptr;
    gl::EGLContext (*eglCreateContext)(gl::EGLDisplay, gl::EGLConfig, gl::EGLContext, const gl::EGLint*) = nullptr;
    gl::EGLBoolean (*eglDestroyContext)(gl::EGLDisplay, gl::EGLContext) = nullptr;
    gl::EGLBoolean (*eglMakeCurrent)(gl::EGLDisplay, gl::EGLSurface, gl::EGLSurface, gl::EGLContext) = nullptr;
    gl::EGLBoolean (*eglReleaseThread)() = nullptr;
    const char* (*eglQueryString)(gl::EGLDisplay, gl::EGLint) = nullptr;
    gl::EGLint (*eglGetError)() = nullptr;
    // GBM (the fallback platform)
    void* (*gbm_create_device)(int) = nullptr;
    void (*gbm_device_destroy)(void*) = nullptr;
    // GLES 3
    const unsigned char* (*glGetString)(gl::GLenum) = nullptr;
    gl::GLenum (*glGetError)() = nullptr;
    gl::GLuint (*glCreateShader)(gl::GLenum) = nullptr;
    void (*glShaderSource)(gl::GLuint, gl::GLsizei, const gl::GLchar* const*, const gl::GLint*) = nullptr;
    void (*glCompileShader)(gl::GLuint) = nullptr;
    void (*glGetShaderiv)(gl::GLuint, gl::GLenum, gl::GLint*) = nullptr;
    void (*glGetShaderInfoLog)(gl::GLuint, gl::GLsizei, gl::GLsizei*, gl::GLchar*) = nullptr;
    void (*glDeleteShader)(gl::GLuint) = nullptr;
    gl::GLuint (*glCreateProgram)() = nullptr;
    void (*glAttachShader)(gl::GLuint, gl::GLuint) = nullptr;
    void (*glLinkProgram)(gl::GLuint) = nullptr;
    void (*glGetProgramiv)(gl::GLuint, gl::GLenum, gl::GLint*) = nullptr;
    void (*glGetProgramInfoLog)(gl::GLuint, gl::GLsizei, gl::GLsizei*, gl::GLchar*) = nullptr;
    void (*glDeleteProgram)(gl::GLuint) = nullptr;
    void (*glUseProgram)(gl::GLuint) = nullptr;
    gl::GLint (*glGetUniformLocation)(gl::GLuint, const gl::GLchar*) = nullptr;
    void (*glUniform1i)(gl::GLint, gl::GLint) = nullptr;
    void (*glUniform1f)(gl::GLint, gl::GLfloat) = nullptr;
    void (*glUniform2f)(gl::GLint, gl::GLfloat, gl::GLfloat) = nullptr;
    void (*glGenBuffers)(gl::GLsizei, gl::GLuint*) = nullptr;
    void (*glDeleteBuffers)(gl::GLsizei, const gl::GLuint*) = nullptr;
    void (*glBindBuffer)(gl::GLenum, gl::GLuint) = nullptr;
    void (*glBufferData)(gl::GLenum, gl::GLsizeiptr, const void*, gl::GLenum) = nullptr;
    void (*glGenVertexArrays)(gl::GLsizei, gl::GLuint*) = nullptr;
    void (*glDeleteVertexArrays)(gl::GLsizei, const gl::GLuint*) = nullptr;
    void (*glBindVertexArray)(gl::GLuint) = nullptr;
    void (*glVertexAttribPointer)(gl::GLuint, gl::GLint, gl::GLenum, gl::GLboolean, gl::GLsizei, const void*) = nullptr;
    void (*glEnableVertexAttribArray)(gl::GLuint) = nullptr;
    void (*glVertexAttribDivisor)(gl::GLuint, gl::GLuint) = nullptr;
    void (*glDrawArrays)(gl::GLenum, gl::GLint, gl::GLsizei) = nullptr;
    void (*glDrawArraysInstanced)(gl::GLenum, gl::GLint, gl::GLsizei, gl::GLsizei) = nullptr;
    void (*glGenTextures)(gl::GLsizei, gl::GLuint*) = nullptr;
    void (*glDeleteTextures)(gl::GLsizei, const gl::GLuint*) = nullptr;
    void (*glBindTexture)(gl::GLenum, gl::GLuint) = nullptr;
    void (*glActiveTexture)(gl::GLenum) = nullptr;
    void (*glTexStorage2D)(gl::GLenum, gl::GLsizei, gl::GLenum, gl::GLsizei, gl::GLsizei) = nullptr;
    void (*glTexParameteri)(gl::GLenum, gl::GLenum, gl::GLint) = nullptr;
    void (*glTexSubImage2D)(gl::GLenum, gl::GLint, gl::GLint, gl::GLint, gl::GLsizei, gl::GLsizei, gl::GLenum, gl::GLenum, const void*) = nullptr;
    void (*glGenFramebuffers)(gl::GLsizei, gl::GLuint*) = nullptr;
    void (*glDeleteFramebuffers)(gl::GLsizei, const gl::GLuint*) = nullptr;
    void (*glBindFramebuffer)(gl::GLenum, gl::GLuint) = nullptr;
    void (*glFramebufferTexture2D)(gl::GLenum, gl::GLenum, gl::GLenum, gl::GLuint, gl::GLint) = nullptr;
    gl::GLenum (*glCheckFramebufferStatus)(gl::GLenum) = nullptr;
    void (*glGenRenderbuffers)(gl::GLsizei, gl::GLuint*) = nullptr;
    void (*glDeleteRenderbuffers)(gl::GLsizei, const gl::GLuint*) = nullptr;
    void (*glBindRenderbuffer)(gl::GLenum, gl::GLuint) = nullptr;
    void (*glRenderbufferStorage)(gl::GLenum, gl::GLenum, gl::GLsizei, gl::GLsizei) = nullptr;
    void (*glFramebufferRenderbuffer)(gl::GLenum, gl::GLenum, gl::GLenum, gl::GLuint) = nullptr;
    void (*glInvalidateFramebuffer)(gl::GLenum, gl::GLsizei, const gl::GLenum*) = nullptr;
    void (*glViewport)(gl::GLint, gl::GLint, gl::GLsizei, gl::GLsizei) = nullptr;
    void (*glClearColor)(gl::GLfloat, gl::GLfloat, gl::GLfloat, gl::GLfloat) = nullptr;
    void (*glClearStencil)(gl::GLint) = nullptr;
    void (*glClear)(gl::GLbitfield) = nullptr;
    void (*glEnable)(gl::GLenum) = nullptr;
    void (*glDisable)(gl::GLenum) = nullptr;
    void (*glBlendFunc)(gl::GLenum, gl::GLenum) = nullptr;
    void (*glBlendEquation)(gl::GLenum) = nullptr;
    void (*glStencilFunc)(gl::GLenum, gl::GLint, gl::GLuint) = nullptr;
    void (*glStencilOp)(gl::GLenum, gl::GLenum, gl::GLenum) = nullptr;
    void (*glStencilMask)(gl::GLuint) = nullptr;
    void (*glColorMask)(gl::GLboolean, gl::GLboolean, gl::GLboolean, gl::GLboolean) = nullptr;
    void (*glPixelStorei)(gl::GLenum, gl::GLint) = nullptr;
    void (*glReadPixels)(gl::GLint, gl::GLint, gl::GLsizei, gl::GLsizei, gl::GLenum, gl::GLenum, void*) = nullptr;
    void (*glFinish)() = nullptr;

    void* egl = nullptr; void* gles = nullptr; void* gbm = nullptr;

    bool load(std::string& why)
    {
        egl = dlopen("libEGL.so.1", RTLD_NOW | RTLD_LOCAL);
        gles = dlopen("libGLESv2.so.2", RTLD_NOW | RTLD_LOCAL);
        if (!egl || !gles) { why = "libEGL.so.1 / libGLESv2.so.2 not found"; return false; }
        gbm = dlopen("libgbm.so.1", RTLD_NOW | RTLD_LOCAL);   // optional
        bool ok = true;
        auto E = [&](auto& fn, const char* name, bool need = true) {
            void* p = dlsym(egl, name);
            fn = reinterpret_cast<std::remove_reference_t<decltype(fn)>>(p);
            if (!p && need) { ok = false; why = std::string("missing ") + name; }
        };
        E(eglGetProcAddress, "eglGetProcAddress");
        E(eglGetPlatformDisplay, "eglGetPlatformDisplay", false);
        E(eglInitialize, "eglInitialize"); E(eglTerminate, "eglTerminate"); E(eglBindAPI, "eglBindAPI");
        E(eglChooseConfig, "eglChooseConfig"); E(eglCreateContext, "eglCreateContext"); E(eglDestroyContext, "eglDestroyContext");
        E(eglMakeCurrent, "eglMakeCurrent"); E(eglReleaseThread, "eglReleaseThread"); E(eglQueryString, "eglQueryString");
        E(eglGetError, "eglGetError");
        if (!ok) return false;
        eglGetPlatformDisplayEXT = reinterpret_cast<decltype(eglGetPlatformDisplayEXT)>(eglGetProcAddress("eglGetPlatformDisplayEXT"));
        if (gbm)
        {
            gbm_create_device = reinterpret_cast<decltype(gbm_create_device)>(dlsym(gbm, "gbm_create_device"));
            gbm_device_destroy = reinterpret_cast<decltype(gbm_device_destroy)>(dlsym(gbm, "gbm_device_destroy"));
        }
        auto G = [&](auto& fn, const char* name) {
            void* p = dlsym(gles, name);
            if (!p) p = eglGetProcAddress(name);
            fn = reinterpret_cast<std::remove_reference_t<decltype(fn)>>(p);
            if (!p) { ok = false; why = std::string("missing ") + name; }
        };
        G(glGetString, "glGetString"); G(glGetError, "glGetError");
        G(glCreateShader, "glCreateShader"); G(glShaderSource, "glShaderSource"); G(glCompileShader, "glCompileShader");
        G(glGetShaderiv, "glGetShaderiv"); G(glGetShaderInfoLog, "glGetShaderInfoLog"); G(glDeleteShader, "glDeleteShader");
        G(glCreateProgram, "glCreateProgram"); G(glAttachShader, "glAttachShader"); G(glLinkProgram, "glLinkProgram");
        G(glGetProgramiv, "glGetProgramiv"); G(glGetProgramInfoLog, "glGetProgramInfoLog"); G(glDeleteProgram, "glDeleteProgram");
        G(glUseProgram, "glUseProgram"); G(glGetUniformLocation, "glGetUniformLocation");
        G(glUniform1i, "glUniform1i"); G(glUniform1f, "glUniform1f"); G(glUniform2f, "glUniform2f");
        G(glGenBuffers, "glGenBuffers"); G(glDeleteBuffers, "glDeleteBuffers"); G(glBindBuffer, "glBindBuffer"); G(glBufferData, "glBufferData");
        G(glGenVertexArrays, "glGenVertexArrays"); G(glDeleteVertexArrays, "glDeleteVertexArrays"); G(glBindVertexArray, "glBindVertexArray");
        G(glVertexAttribPointer, "glVertexAttribPointer"); G(glEnableVertexAttribArray, "glEnableVertexAttribArray");
        G(glVertexAttribDivisor, "glVertexAttribDivisor"); G(glDrawArrays, "glDrawArrays"); G(glDrawArraysInstanced, "glDrawArraysInstanced");
        G(glGenTextures, "glGenTextures"); G(glDeleteTextures, "glDeleteTextures"); G(glBindTexture, "glBindTexture");
        G(glActiveTexture, "glActiveTexture"); G(glTexStorage2D, "glTexStorage2D"); G(glTexParameteri, "glTexParameteri"); G(glTexSubImage2D, "glTexSubImage2D");
        G(glGenFramebuffers, "glGenFramebuffers"); G(glDeleteFramebuffers, "glDeleteFramebuffers"); G(glBindFramebuffer, "glBindFramebuffer");
        G(glFramebufferTexture2D, "glFramebufferTexture2D"); G(glCheckFramebufferStatus, "glCheckFramebufferStatus");
        G(glGenRenderbuffers, "glGenRenderbuffers"); G(glDeleteRenderbuffers, "glDeleteRenderbuffers"); G(glBindRenderbuffer, "glBindRenderbuffer");
        G(glRenderbufferStorage, "glRenderbufferStorage"); G(glFramebufferRenderbuffer, "glFramebufferRenderbuffer");
        G(glInvalidateFramebuffer, "glInvalidateFramebuffer");
        G(glViewport, "glViewport"); G(glClearColor, "glClearColor"); G(glClearStencil, "glClearStencil"); G(glClear, "glClear");
        G(glEnable, "glEnable"); G(glDisable, "glDisable"); G(glBlendFunc, "glBlendFunc"); G(glBlendEquation, "glBlendEquation");
        G(glStencilFunc, "glStencilFunc"); G(glStencilOp, "glStencilOp"); G(glStencilMask, "glStencilMask"); G(glColorMask, "glColorMask");
        G(glPixelStorei, "glPixelStorei"); G(glReadPixels, "glReadPixels"); G(glFinish, "glFinish");
        return ok;
    }
};

// ---- shaders -------------------------------------------------------------------------------------
// One segment of a beam: a quad around it, and in each pixel the segment's coverage less the largest
// coverage of the line's earlier segments that reach that far (chain A: the three before it; chain B:
// a closed line's first three, for its last three).
static const char* kBeamVs = R"(#version 300 es
layout(location = 0) in vec2 corner;
layout(location = 1) in vec4 seg;    // a, b
layout(location = 2) in vec4 ca;     // chain A: p[k-1], p[k-2]
layout(location = 3) in vec4 cb;     // p[k-3], chain B: q0
layout(location = 4) in vec4 cc;     // q1, q2
layout(location = 5) in vec4 cd;     // q3, half width, -
layout(location = 6) in vec4 col;    // rgb (premultiplied by nothing), alpha
uniform vec2 uSize;
flat out vec4 vSeg; flat out vec4 vA; flat out vec4 vB; flat out vec4 vC; flat out vec4 vD; flat out vec4 vCol;
out vec2 vP;
void main() {
    vec2 a = seg.xy, b = seg.zw, d = b - a;
    float L = length(d);
    vec2 t = L > 1e-4 ? d / L : vec2(1.0, 0.0);
    vec2 n = vec2(-t.y, t.x);
    float e = cd.z + 1.5;
    vec2 p = (corner.x < 0.0 ? a - t * e : b + t * e) + n * (corner.y * e);
    vP = p; vSeg = seg; vA = ca; vB = cb; vC = cc; vD = cd; vCol = col;
    gl_Position = vec4(p / uSize * 2.0 - 1.0, 0.0, 1.0);
}
)";
static const char* kBeamFs = R"(#version 300 es
precision highp float;
flat in vec4 vSeg; flat in vec4 vA; flat in vec4 vB; flat in vec4 vC; flat in vec4 vD; flat in vec4 vCol;
in vec2 vP;
uniform int uOver;   // 0: added beam; 1: hot core laid over (premultiplied, blend ONE, ONE_MINUS_SRC_ALPHA)
out vec4 o;
float hw;
float cov(vec2 a, vec2 b) {
    vec2 pa = vP - a, ba = b - a;
    float h = clamp(dot(pa, ba) / max(dot(ba, ba), 1e-8), 0.0, 1.0);
    float d = length(pa - ba * h);
    return clamp(min(d + 0.5, hw) - max(d - 0.5, -hw), 0.0, 1.0);
}
const float FAR = -1.0e4;
void main() {
    hw = vD.z;
    float c = cov(vSeg.xy, vSeg.zw);
    float m = 0.0;
    if (vA.x > FAR) {
        m = max(m, cov(vA.xy, vSeg.xy));
        if (vA.z > FAR) {
            m = max(m, cov(vA.zw, vA.xy));
            if (vB.x > FAR) m = max(m, cov(vB.xy, vA.zw));
        }
    }
    if (vB.z > FAR) {
        m = max(m, cov(vB.zw, vC.xy));
        m = max(m, cov(vC.xy, vC.zw));
        m = max(m, cov(vC.zw, vD.xy));
    }
    float k = max(c - m, 0.0) * vCol.a;
    if (k <= 0.0) discard;
    o = uOver == 1 ? vec4(vCol.rgb * k, k) : vec4(vCol.rgb * k, 0.0);
}
)";
// the tongue's outline into the stencil (odd-even: a fan from its first point, INVERT)
static const char* kFillVs = R"(#version 300 es
layout(location = 0) in vec2 pos;
uniform vec2 uSize;
void main() { gl_Position = vec4(pos / uSize * 2.0 - 1.0, 0.0, 1.0); }
)";
static const char* kFillFs = R"(#version 300 es
precision mediump float;
out vec4 o;
void main() { o = vec4(0.0); }
)";
// text (GPU drawing only, engine/src/live_rich.rs): one quad a glyph from the distance-field atlas
// (live_font.h), drawn as CHIMERA's label() draws text: a black outline under it, then the glyph
// added ("lighter"); premultiplied, blend ONE, ONE_MINUS_SRC_ALPHA
static const char* kTextVs = R"(#version 300 es
layout(location = 0) in vec2 corner;
layout(location = 1) in vec4 rect;   // x0, y0, x1, y1 (px)
layout(location = 2) in vec4 uv;     // u0, v0, u1, v1
layout(location = 3) in vec4 col;    // rgb, opacity
layout(location = 4) in vec4 prm;    // screen px per atlas px, halo half width (px, 0: none)
uniform vec2 uSize;
out vec2 vUv; flat out vec4 vCol; flat out vec4 vPrm;
void main() {
    vec2 t = corner * 0.5 + 0.5;
    vec2 p = mix(rect.xy, rect.zw, t);
    vUv = mix(uv.xy, uv.zw, t); vCol = col; vPrm = prm;
    gl_Position = vec4(p / uSize * 2.0 - 1.0, 0.0, 1.0);
}
)";
static const char* kTextFs = R"(#version 300 es
precision highp float;
uniform sampler2D uAtlas;
uniform float uSpread;   // atlas px of distance either side of the outline
in vec2 vUv; flat in vec4 vCol; flat in vec4 vPrm;
out vec4 o;
void main() {
    float d = (texture(uAtlas, vUv).r - 0.5) * 2.0 * uSpread * vPrm.x;   // screen px inside the outline
    float g = clamp(0.5 + d, 0.0, 1.0);
    float h = vPrm.y > 0.0 ? clamp(0.5 + d + vPrm.y, 0.0, 1.0) : 0.0;
    float a = vCol.a;
    if (g <= 0.0 && h <= 0.0) discard;
    o = vec4(vCol.rgb * g * a, h * a);
}
)";
// a quad over the whole target
static const char* kQuadVs = R"(#version 300 es
layout(location = 0) in vec2 corner;
void main() { gl_Position = vec4(corner, 0.0, 1.0); }
)";
// the picture 4 x smaller: each pixel the mean of a 4 x 4 block (four bilinear taps)
static const char* kDownFs = R"(#version 300 es
precision highp float;
uniform sampler2D uSrc;
uniform vec2 uSrcSize;
out vec4 o;
void main() {
    vec2 b = (gl_FragCoord.xy - 0.5) * 4.0 + 1.0;
    vec4 s = texture(uSrc, b / uSrcSize) + texture(uSrc, (b + vec2(2.0, 0.0)) / uSrcSize)
           + texture(uSrc, (b + vec2(0.0, 2.0)) / uSrcSize) + texture(uSrc, (b + vec2(2.0, 2.0)) / uSrcSize);
    o = s * 0.25;
}
)";
// the picture with the glow screened over it at 0.75 (the small picture blurred 3 x 3, sigma 0.5 px
// there, and enlarged bilinearly: blurring then enlarging is nine bilinear taps), out as BGR for the
// display's XRGB, alpha 0 so black reads as 0
static const char* kFinalFs = R"(#version 300 es
precision highp float;
uniform sampler2D uPic;
uniform sampler2D uSmall;
uniform vec2 uSmallSize;
out vec4 o;
void main() {
    vec3 a = texelFetch(uPic, ivec2(gl_FragCoord.xy), 0).rgb;
    vec2 s = gl_FragCoord.xy / 4.0;
    const float w0 = 0.7866, w1 = 0.1067;
    vec3 g = vec3(0.0);
    for (int j = -1; j <= 1; ++j)
        for (int i = -1; i <= 1; ++i) {
            float w = (i == 0 ? w0 : w1) * (j == 0 ? w0 : w1);
            g += w * texture(uSmall, (s + vec2(float(i), float(j))) / uSmallSize).rgb;
        }
    vec3 c = a + 0.75 * (g - a * g);
    o = vec4(c.b, c.g, c.r, 0.0);
}
)";

// which 8 x 8 tiles of the picture differ from the last picture: one fragment a tile, 1 if any pixel does
static const char* kDiffFs = R"(#version 300 es
precision highp float;
precision highp int;
uniform highp sampler2D uA;
uniform highp sampler2D uB;
uniform vec2 uSize;
out vec4 o;
void main() {
    ivec2 t = ivec2(gl_FragCoord.xy) * 8;
    ivec2 n = ivec2(uSize);
    for (int j = 0; j < 8; ++j)
        for (int i = 0; i < 8; ++i) {
            ivec2 p = t + ivec2(i, j);
            if (p.x < n.x && p.y < n.y && texelFetch(uA, p, 0) != texelFetch(uB, p, 0)) { o = vec4(1.0); return; }
        }
    o = vec4(0.0);
}
)";
// the changed tiles packed side by side, to read them back in one go: one instance a tile, its slot
// in the packed picture and its place in the picture (px)
static const char* kGatherVs = R"(#version 300 es
layout(location = 0) in vec2 corner;
layout(location = 1) in vec4 tile;
uniform vec2 uSize;
flat out ivec2 vOff;
void main() {
    vec2 p = tile.xy + (corner * 0.5 + 0.5) * 8.0;
    gl_Position = vec4(p / uSize * 2.0 - 1.0, 0.0, 1.0);
    vOff = ivec2(tile.zw) - ivec2(tile.xy);
}
)";
static const char* kGatherFs = R"(#version 300 es
precision highp float;
uniform highp sampler2D uSrc;
flat in ivec2 vOff;
out vec4 o;
void main() { o = texelFetch(uSrc, ivec2(gl_FragCoord.xy) + vOff, 0); }
)";

class GpuRaster
{
public:
    int W = 0, H = 0;
    std::vector<uint32_t> pic;   // XRGB, 0 = black
    // The picture in kTile x kTile tiles: the ones the last frame changed in pic (the GPU compares
    // each picture with the last, so only those are read back), and the box round them
    static constexpr int kTile = 8;
    int TW = 0, TH = 0;
    std::vector<uint8_t> dirtyTiles;
    Rect dirty;
    long readPx = 0;             // px the last frame read back (the tiles, and the list of them)
    bool tiles = false;          // the GPU finds the changed tiles (false: why in tilesWhy)
    std::string tilesWhy;
    std::string renderer;        // GL_RENDERER, GL_VERSION
    // timings of the last frame, ms of this thread's CPU: building the segments, submitting, reading back
    double tBuild = 0, tSubmit = 0, tRead = 0; int segs = 0;
    unsigned glError = 0;        // the first GL error the last frame met (0 none)

    // Starts EGL and GLES 3 on this thread. allowSoftware: accept Mesa's software renderers (tests).
    bool init(int w, int h, bool allowSoftware, std::string& why)
    {
        W = w; H = h; QW = (w + 3) / 4; QH = (h + 3) / 4;
        TW = (w + kTile - 1) / kTile; TH = (h + kTile - 1) / kTile;
        PH = ((TW * TH + kPackRow - 1) / kPackRow) * kTile;
        pic.assign((size_t)w * h, 0);
        dirtyTiles.assign((size_t)TW * TH, 0);
        tileFlags_.assign((size_t)TW * TH, 0);
        packed_.assign((size_t)kPackRow * kTile * PH, 0);
        if (!f_.load(why)) return false;
        if (!openDisplay(why)) return false;
        f_.eglBindAPI(gl::EGL_OPENGL_ES_API);
        gl::EGLConfig cfg = nullptr; gl::EGLint ncfg = 0;
        const gl::EGLint ca[] = {gl::EGL_RENDERABLE_TYPE, gl::EGL_OPENGL_ES3_BIT, gl::EGL_SURFACE_TYPE, 0, gl::EGL_NONE};
        const char* ext = f_.eglQueryString(dpy_, gl::EGL_EXTENSIONS);
        const bool noConfig = ext && std::strstr(ext, "EGL_KHR_no_config_context");
        if (!noConfig && (!f_.eglChooseConfig(dpy_, ca, &cfg, 1, &ncfg) || ncfg < 1)) { why = "no GLES 3 config"; return false; }
        const gl::EGLint xa[] = {gl::EGL_CONTEXT_MAJOR_VERSION, 3, gl::EGL_CONTEXT_MINOR_VERSION, 0, gl::EGL_NONE};
        ctx_ = f_.eglCreateContext(dpy_, noConfig ? nullptr : cfg, nullptr, xa);
        if (!ctx_) { why = "eglCreateContext failed (" + hex(f_.eglGetError()) + ")"; return false; }
        if (!f_.eglMakeCurrent(dpy_, nullptr, nullptr, ctx_)) { why = "eglMakeCurrent failed (" + hex(f_.eglGetError()) + ")"; return false; }
        const char* r = (const char*)f_.glGetString(gl::GL_RENDERER);
        const char* v = (const char*)f_.glGetString(gl::GL_VERSION);
        renderer = std::string(r ? r : "?") + ", " + (v ? v : "?") + ", " + platform_;
        if (!allowSoftware && r && (std::strstr(r, "llvmpipe") || std::strstr(r, "softpipe") || std::strstr(r, "Software") || std::strstr(r, "swrast")))
        { why = "only a software renderer: " + renderer; return false; }
        if (!buildPrograms(why) || !buildTargets(why)) return false;
        ok_ = true;
        return true;
    }

    void shutdown()
    {
        if (ctx_)
        {
            if (ok_)
            {
                const gl::GLuint fbs[] = {fbA_, fbS_, fbD_[0], fbD_[1], fbT_, fbP_};
                f_.glDeleteFramebuffers(6, fbs);
                const gl::GLuint tx[] = {txA_, txS_, txD_[0], txD_[1], txT_, txP_};
                f_.glDeleteTextures(6, tx);
                f_.glDeleteBuffers(1, &vbGather_);
                f_.glDeleteVertexArrays(1, &vaGather_);
                f_.glDeleteRenderbuffers(1, &rbSt_);
                const gl::GLuint bufs[] = {vbQuad_, vbStatic_, vbMoving_, vbFill_, vbText_};
                f_.glDeleteBuffers(5, bufs);
                const gl::GLuint vas[] = {vaStatic_, vaMoving_, vaFill_, vaQuad_, vaText_};
                f_.glDeleteVertexArrays(5, vas);
                f_.glDeleteTextures(1, &txAtlas_);
                for (gl::GLuint p : {pBeam_, pFill_, pDown_, pFinal_, pText_, pDiff_, pGather_}) if (p) f_.glDeleteProgram(p);
            }
            f_.eglMakeCurrent(dpy_, nullptr, nullptr, nullptr);
            f_.eglDestroyContext(dpy_, ctx_);
        }
        // the surfaceless display is the whole process's: every instance, and every other plugin that
        // draws this way, has the same one, and terminating it would take theirs away. Only a GBM
        // display is ours alone (made from gbmDev_, which goes below).
        if (dpy_ && gbmDev_) f_.eglTerminate(dpy_);
        if (f_.eglReleaseThread) f_.eglReleaseThread();
        if (gbmDev_ && f_.gbm_device_destroy) f_.gbm_device_destroy(gbmDev_);
        if (gbmFd_ >= 0) close(gbmFd_);
        ctx_ = nullptr; dpy_ = nullptr; gbmDev_ = nullptr; gbmFd_ = -1; ok_ = false;
        // the libraries stay loaded: unloading Mesa inside MPC's process is not worth the risk
    }
    ~GpuRaster() { shutdown(); }

    // The parts that never move: kept on the GPU; the picture is the static parts alone.
    void buildStatic(const ChimeraLiveCmd* c, int n, const float* pts)
    {
        statBatches_.clear(); inst_.clear();
        Rect box;
        for (int k = 0; k < n; ++k) addCmd(c[k], pts, statBatches_, box);
        upload(vbStatic_, inst_);
        nStatic_ = (int)(inst_.size() / kFloats);
        movBatches_.clear(); fill_.clear(); text_.clear();
        render(true);
    }

    // the whole last picture (tests only: checks that what was read back is all that changed)
    void readAll(std::vector<uint32_t>& out)
    {
        out.assign((size_t)W * H, 0);
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, fbD_[cur_ ^ 1]);
        f_.glPixelStorei(gl::GL_PACK_ALIGNMENT, 4);
        f_.glReadPixels(0, 0, W, H, gl::GL_RGBA, gl::GL_UNSIGNED_BYTE, out.data());
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, 0);
    }

    // One frame: the static parts and these moving parts, read back where the picture changed.
    // alphas: each point's own opacity, for the commands flagged kPointAlpha (the 3D head, faded with
    // depth); maxBlend: lines blend by their brightest, not by adding (the 3D head, as CHIMERA's web view)
    void frame(const ChimeraLiveCmd* c, int n, const float* pts, const float* alphas = nullptr, bool maxBlend = false)
    {
        const double t0 = clk();
        movBatches_.clear(); inst_.clear(); fill_.clear(); text_.clear();
        maxBlend_ = maxBlend;
        for (int k = 0; k < n; ++k)
        {
            Rect cb;
            if (c[k].kind == kFill)
            {
                const float* p = pts + 2 * c[k].first;
                fill_.assign(p, p + 2 * c[k].count);
            }
            else if (c[k].kind == kText) addText(c[k], pts, cb);
            else addCmd(c[k], pts, movBatches_, cb, alphas);
        }
        segs = nStatic_ + (int)(inst_.size() / kFloats);
        tBuild = clk() - t0;
        upload(vbMoving_, inst_);
        if (!fill_.empty()) upload(vbFill_, fill_);
        if (!text_.empty()) upload(vbText_, text_);
        render(false);
    }

private:
    static constexpr int kFloats = 24;   // per segment: 6 x vec4
    static constexpr uint8_t kPointAlpha = 1;   // ChimeraLiveCmd.pad[0]: the points have their own opacities
    bool maxBlend_ = false;
    std::vector<float> simpA_;
    static constexpr float kFar = -2.0e4f;
    struct Batch { bool over, clip; int first, count; };
    GlFns f_;
    gl::EGLDisplay dpy_ = nullptr; gl::EGLContext ctx_ = nullptr;
    void* gbmDev_ = nullptr; int gbmFd_ = -1;
    std::string platform_;
    bool ok_ = false;
    int QW = 0, QH = 0;
    gl::GLuint pBeam_ = 0, pFill_ = 0, pDown_ = 0, pFinal_ = 0;
    gl::GLint uBeamSize_ = -1, uBeamOver_ = -1, uFillSize_ = -1, uDownSrc_ = -1, uDownSize_ = -1, uFinPic_ = -1, uFinSmall_ = -1, uFinSize_ = -1;
    gl::GLuint vbQuad_ = 0, vbStatic_ = 0, vbMoving_ = 0, vbFill_ = 0;
    gl::GLuint vaStatic_ = 0, vaMoving_ = 0, vaFill_ = 0, vaQuad_ = 0;
    gl::GLuint txA_ = 0, txS_ = 0, txD_[2] = {0, 0}, rbSt_ = 0, fbA_ = 0, fbS_ = 0, fbD_[2] = {0, 0};
    std::vector<float> inst_, fill_, simp_;
    std::vector<uint8_t> keep_;
    std::vector<Batch> statBatches_, movBatches_;
    int nStatic_ = 0;
    // text: glyph instances (kTextFloats each), the atlas
    static constexpr int kTextFloats = 16;
    std::vector<float> text_;
    gl::GLuint pText_ = 0, vbText_ = 0, vaText_ = 0, txAtlas_ = 0;
    gl::GLint uTextSize_ = -1, uTextAtlas_ = -1, uTextSpread_ = -1;
    // the final picture twice (this frame's and the last, in turn), the tiles that differ, the
    // changed tiles packed kPackRow to a row
    static constexpr int kPackRow = 64;
    int PH = 0;
    int cur_ = 0;
    gl::GLuint pDiff_ = 0, pGather_ = 0, txT_ = 0, fbT_ = 0, txP_ = 0, fbP_ = 0, vbGather_ = 0, vaGather_ = 0;
    gl::GLint uDiffA_ = -1, uDiffB_ = -1, uDiffSize_ = -1, uGatherSize_ = -1, uGatherSrc_ = -1;
    std::vector<uint32_t> tileFlags_, packed_;
    std::vector<float> gather_;
    std::vector<int> changed_;

    static const font::Glyph* glyph(uint32_t cp)
    {
        int lo = 0, hi = font::kGlyphCount - 1;
        while (lo <= hi)
        {
            const int m = (lo + hi) / 2;
            if (font::kGlyphs[m].cp == cp) return &font::kGlyphs[m];
            if (font::kGlyphs[m].cp < cp) lo = m + 1; else hi = m - 1;
        }
        return nullptr;
    }
    // a text command's glyphs into text_ (live.rs TEXT: the anchor, (baseline, 0), then (pen x, code point) a glyph)
    void addText(const ChimeraLiveCmd& d, const float* pts, Rect& box)
    {
        if (d.count < 2) return;
        const float* p = pts + 2 * d.first;
        const float ax = p[0], ay = p[1], base = p[2];
        const float s = d.width / (float)font::kRender;
        const float halo = d.closed ? std::min(4.0f, std::max(3.0f, d.width * 0.22f)) * 0.5f : 0.0f;
        const int flags = d.pad[0];
        for (uint32_t i = 2; i < d.count; ++i)
        {
            const font::Glyph* gl = glyph((uint32_t)p[2 * i + 1]);
            if (!gl || gl->w == 0) continue;
            float x0 = p[2 * i] + gl->ox * s, y0 = base + gl->oy * s, x1 = x0 + gl->w * s, y1 = y0 + gl->h * s;
            if (flags & 1) { x0 = 2 * ax - x0; x1 = 2 * ax - x1; y0 = 2 * ay - y0; y1 = 2 * ay - y1; }   // half a turn
            if (flags & 2) { x0 = 2 * ax - x0; x1 = 2 * ax - x1; }                                       // mirrored
            const float v[kTextFloats] = {x0, y0, x1, y1,
                                          (float)gl->x / font::kAtlasW, (float)gl->y / font::kAtlasH,
                                          (float)(gl->x + gl->w) / font::kAtlasW, (float)(gl->y + gl->h) / font::kAtlasH,
                                          d.r / 255.0f, d.g / 255.0f, d.b / 255.0f, d.o0,
                                          s, halo, 0, 0};
            text_.insert(text_.end(), v, v + kTextFloats);
            const float e = halo + 2;
            box = box.unite(Rect{(int)std::floor(std::min(x0, x1) - e), (int)std::floor(std::min(y0, y1) - e),
                                 (int)std::ceil(std::max(x0, x1) + e) + 1, (int)std::ceil(std::max(y0, y1) + e) + 1});
        }
    }

    void readChanged()
    {
        // which tiles differ from the last picture
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, fbT_);
        f_.glViewport(0, 0, TW, TH);
        startPass();
        f_.glUseProgram(pDiff_);
        f_.glActiveTexture(gl::GL_TEXTURE0);
        f_.glBindTexture(gl::GL_TEXTURE_2D, txD_[cur_]);
        f_.glActiveTexture(gl::GL_TEXTURE0 + 1);
        f_.glBindTexture(gl::GL_TEXTURE_2D, txD_[cur_ ^ 1]);
        f_.glUniform1i(uDiffA_, 0); f_.glUniform1i(uDiffB_, 1);
        f_.glUniform2f(uDiffSize_, (float)W, (float)H);
        f_.glBindVertexArray(vaQuad_);
        f_.glDrawArrays(gl::GL_TRIANGLE_STRIP, 0, 4);
        f_.glActiveTexture(gl::GL_TEXTURE0);
        f_.glReadPixels(0, 0, TW, TH, gl::GL_RGBA, gl::GL_UNSIGNED_BYTE, tileFlags_.data());
        readPx = (long)TW * TH;
        changed_.clear(); gather_.clear();
        dirty = Rect();
        for (int ty = 0; ty < TH; ++ty)
            for (int tx = 0; tx < TW; ++tx)
            {
                const size_t i = (size_t)ty * TW + tx;
                dirtyTiles[i] = tileFlags_[i] != 0;
                if (!dirtyTiles[i]) continue;
                const int k = (int)changed_.size();
                changed_.push_back((int)i);
                const float v[4] = {(float)(k % kPackRow * kTile), (float)(k / kPackRow * kTile), (float)(tx * kTile), (float)(ty * kTile)};
                gather_.insert(gather_.end(), v, v + 4);
                dirty = dirty.unite(Rect{tx * kTile, ty * kTile, std::min(W, (tx + 1) * kTile), std::min(H, (ty + 1) * kTile)});
            }
        if (changed_.empty()) return;
        // those tiles side by side, read back in one go, then each put in its place
        const int n = (int)changed_.size();
        const int rows = (n + kPackRow - 1) / kPackRow * kTile;
        const int pw = kPackRow * kTile;
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, fbP_);
        f_.glViewport(0, 0, pw, PH);
        startPass();   // only the drawn tiles are read back: the rest needs no old picture either
        f_.glUseProgram(pGather_);
        f_.glUniform2f(uGatherSize_, (float)pw, (float)PH);
        f_.glBindTexture(gl::GL_TEXTURE_2D, txD_[cur_]);
        f_.glUniform1i(uGatherSrc_, 0);
        upload(vbGather_, gather_);
        f_.glBindVertexArray(vaGather_);
        f_.glDrawArraysInstanced(gl::GL_TRIANGLE_STRIP, 0, 4, n);
        f_.glBindVertexArray(0);
        // a part row of tiles is read whole: a call less, and at most kPackRow - 1 tiles more
        f_.glReadPixels(0, 0, pw, rows, gl::GL_RGBA, gl::GL_UNSIGNED_BYTE, packed_.data());
        readPx += (long)pw * rows;
        for (int k = 0; k < n; ++k)
        {
            const int tx = changed_[k] % TW, ty = changed_[k] / TW;
            const int x0 = tx * kTile, w = std::min(kTile, W - x0);
            const uint32_t* src = &packed_[(size_t)(k / kPackRow * kTile) * pw + (size_t)(k % kPackRow * kTile)];
            for (int j = 0; j < kTile && ty * kTile + j < H; ++j)
                std::memcpy(&pic[(size_t)(ty * kTile + j) * W + x0], src + (size_t)j * pw, (size_t)w * 4);
        }
    }

    static std::string hex(int v) { char b[16]; std::snprintf(b, sizeof b, "0x%x", v); return b; }
    static double clk()
    {
        timespec t; clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t);
        return (double)t.tv_sec * 1e3 + t.tv_nsec * 1e-6;
    }

    bool openDisplay(std::string& why)
    {
        // Mesa's surfaceless platform finds the GPU's render node itself; GBM on a render node is the fallback.
        auto get = [&](gl::EGLenum plat, void* native) -> gl::EGLDisplay {
            if (f_.eglGetPlatformDisplay) return f_.eglGetPlatformDisplay(plat, native, nullptr);
            if (f_.eglGetPlatformDisplayEXT) return f_.eglGetPlatformDisplayEXT(plat, native, nullptr);
            return nullptr;
        };
        dpy_ = get(gl::EGL_PLATFORM_SURFACELESS_MESA, nullptr);
        gl::EGLint maj = 0, mi = 0;
        if (dpy_ && f_.eglInitialize(dpy_, &maj, &mi)) { platform_ = "surfaceless"; return true; }
        dpy_ = nullptr;
        if (f_.gbm_create_device)
            for (int i = 128; i < 132 && !dpy_; ++i)
            {
                char p[32]; std::snprintf(p, sizeof p, "/dev/dri/renderD%d", i);
                const int fd = open(p, O_RDWR | O_CLOEXEC);
                if (fd < 0) continue;
                void* dev = f_.gbm_create_device(fd);
                gl::EGLDisplay d = dev ? get(gl::EGL_PLATFORM_GBM_KHR, dev) : nullptr;
                if (d && f_.eglInitialize(d, &maj, &mi)) { dpy_ = d; gbmDev_ = dev; gbmFd_ = fd; platform_ = std::string("gbm ") + p; return true; }
                if (dev) f_.gbm_device_destroy(dev);
                close(fd);
            }
        why = "no EGL display (surfaceless or GBM)";
        return false;
    }

    gl::GLuint shader(gl::GLenum type, const char* src, std::string& why)
    {
        const gl::GLuint s = f_.glCreateShader(type);
        f_.glShaderSource(s, 1, &src, nullptr);
        f_.glCompileShader(s);
        gl::GLint ok = 0; f_.glGetShaderiv(s, gl::GL_COMPILE_STATUS, &ok);
        if (!ok) { char log[512] = {}; f_.glGetShaderInfoLog(s, sizeof log, nullptr, log); why = std::string("shader: ") + log; f_.glDeleteShader(s); return 0; }
        return s;
    }
    gl::GLuint program(const char* vs, const char* fs, std::string& why)
    {
        const gl::GLuint v = shader(gl::GL_VERTEX_SHADER, vs, why), fr = v ? shader(gl::GL_FRAGMENT_SHADER, fs, why) : 0;
        if (!v || !fr) { if (v) f_.glDeleteShader(v); return 0; }
        const gl::GLuint p = f_.glCreateProgram();
        f_.glAttachShader(p, v); f_.glAttachShader(p, fr);
        f_.glLinkProgram(p);
        f_.glDeleteShader(v); f_.glDeleteShader(fr);
        gl::GLint ok = 0; f_.glGetProgramiv(p, gl::GL_LINK_STATUS, &ok);
        if (!ok) { char log[512] = {}; f_.glGetProgramInfoLog(p, sizeof log, nullptr, log); why = std::string("link: ") + log; f_.glDeleteProgram(p); return 0; }
        return p;
    }

    void beamArray(gl::GLuint va, gl::GLuint vb)
    {
        f_.glBindVertexArray(va);
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vbQuad_);
        f_.glEnableVertexAttribArray(0);
        f_.glVertexAttribPointer(0, 2, gl::GL_FLOAT, gl::GL_FALSE, 8, nullptr);
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vb);
        for (int i = 0; i < 6; ++i)
        {
            f_.glEnableVertexAttribArray((gl::GLuint)(1 + i));
            f_.glVertexAttribPointer((gl::GLuint)(1 + i), 4, gl::GL_FLOAT, gl::GL_FALSE, kFloats * 4, reinterpret_cast<const void*>((intptr_t)(16 * i)));
            f_.glVertexAttribDivisor((gl::GLuint)(1 + i), 1);
        }
        f_.glBindVertexArray(0);
    }

    bool buildPrograms(std::string& why)
    {
        pBeam_ = program(kBeamVs, kBeamFs, why); if (!pBeam_) return false;
        pFill_ = program(kFillVs, kFillFs, why); if (!pFill_) return false;
        pDown_ = program(kQuadVs, kDownFs, why); if (!pDown_) return false;
        pFinal_ = program(kQuadVs, kFinalFs, why); if (!pFinal_) return false;
        pText_ = program(kTextVs, kTextFs, why); if (!pText_) return false;
        // the changed tiles: without them (a driver that will not build these), every frame is read back whole
        {
            std::string w;
            pDiff_ = program(kQuadVs, kDiffFs, w);
            pGather_ = pDiff_ ? program(kGatherVs, kGatherFs, w) : 0;
            tiles = pDiff_ && pGather_;
            if (!tiles) tilesWhy = w;
        }
        uDiffA_ = f_.glGetUniformLocation(pDiff_, "uA"); uDiffB_ = f_.glGetUniformLocation(pDiff_, "uB");
        uDiffSize_ = f_.glGetUniformLocation(pDiff_, "uSize");
        uGatherSize_ = f_.glGetUniformLocation(pGather_, "uSize"); uGatherSrc_ = f_.glGetUniformLocation(pGather_, "uSrc");
        uTextSize_ = f_.glGetUniformLocation(pText_, "uSize"); uTextAtlas_ = f_.glGetUniformLocation(pText_, "uAtlas");
        uTextSpread_ = f_.glGetUniformLocation(pText_, "uSpread");
        uBeamSize_ = f_.glGetUniformLocation(pBeam_, "uSize"); uBeamOver_ = f_.glGetUniformLocation(pBeam_, "uOver");
        uFillSize_ = f_.glGetUniformLocation(pFill_, "uSize");
        uDownSrc_ = f_.glGetUniformLocation(pDown_, "uSrc"); uDownSize_ = f_.glGetUniformLocation(pDown_, "uSrcSize");
        uFinPic_ = f_.glGetUniformLocation(pFinal_, "uPic"); uFinSmall_ = f_.glGetUniformLocation(pFinal_, "uSmall");
        uFinSize_ = f_.glGetUniformLocation(pFinal_, "uSmallSize");
        const float quad[8] = {-1, -1, 1, -1, -1, 1, 1, 1};
        gl::GLuint b[4]; f_.glGenBuffers(4, b);
        vbQuad_ = b[0]; vbStatic_ = b[1]; vbMoving_ = b[2]; vbFill_ = b[3];
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vbQuad_);
        f_.glBufferData(gl::GL_ARRAY_BUFFER, sizeof quad, quad, gl::GL_STATIC_DRAW);
        gl::GLuint va[4]; f_.glGenVertexArrays(4, va);
        vaStatic_ = va[0]; vaMoving_ = va[1]; vaFill_ = va[2]; vaQuad_ = va[3];
        beamArray(vaStatic_, vbStatic_);
        beamArray(vaMoving_, vbMoving_);
        f_.glBindVertexArray(vaFill_);
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vbFill_);
        f_.glEnableVertexAttribArray(0);
        f_.glVertexAttribPointer(0, 2, gl::GL_FLOAT, gl::GL_FALSE, 8, nullptr);
        f_.glBindVertexArray(vaQuad_);
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vbQuad_);
        f_.glEnableVertexAttribArray(0);
        f_.glVertexAttribPointer(0, 2, gl::GL_FLOAT, gl::GL_FALSE, 8, nullptr);
        // text: the quad's corners, then one instance a glyph
        f_.glGenBuffers(1, &vbText_);
        f_.glGenVertexArrays(1, &vaText_);
        f_.glBindVertexArray(vaText_);
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vbQuad_);
        f_.glEnableVertexAttribArray(0);
        f_.glVertexAttribPointer(0, 2, gl::GL_FLOAT, gl::GL_FALSE, 8, nullptr);
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vbText_);
        for (int i = 0; i < 4; ++i)
        {
            f_.glEnableVertexAttribArray((gl::GLuint)(1 + i));
            f_.glVertexAttribPointer((gl::GLuint)(1 + i), 4, gl::GL_FLOAT, gl::GL_FALSE, kTextFloats * 4, reinterpret_cast<const void*>((intptr_t)(16 * i)));
            f_.glVertexAttribDivisor((gl::GLuint)(1 + i), 1);
        }
        f_.glBindVertexArray(0);
        // the gather: the quad's corners, then one instance a tile
        f_.glGenBuffers(1, &vbGather_);
        f_.glGenVertexArrays(1, &vaGather_);
        f_.glBindVertexArray(vaGather_);
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vbQuad_);
        f_.glEnableVertexAttribArray(0);
        f_.glVertexAttribPointer(0, 2, gl::GL_FLOAT, gl::GL_FALSE, 8, nullptr);
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vbGather_);
        f_.glEnableVertexAttribArray(1);
        f_.glVertexAttribPointer(1, 4, gl::GL_FLOAT, gl::GL_FALSE, 16, nullptr);
        f_.glVertexAttribDivisor(1, 1);
        f_.glBindVertexArray(0);
        // the atlas (one channel, filtered)
        f_.glGenTextures(1, &txAtlas_);
        f_.glBindTexture(gl::GL_TEXTURE_2D, txAtlas_);
        f_.glTexStorage2D(gl::GL_TEXTURE_2D, 1, gl::GL_R8, font::kAtlasW, font::kAtlasH);
        f_.glPixelStorei(gl::GL_UNPACK_ALIGNMENT, 1);
        f_.glTexSubImage2D(gl::GL_TEXTURE_2D, 0, 0, 0, font::kAtlasW, font::kAtlasH, gl::GL_RED, gl::GL_UNSIGNED_BYTE, font::kAtlas);
        f_.glTexParameteri(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_MIN_FILTER, gl::GL_LINEAR);
        f_.glTexParameteri(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_MAG_FILTER, gl::GL_LINEAR);
        f_.glTexParameteri(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_WRAP_S, gl::GL_CLAMP_TO_EDGE);
        f_.glTexParameteri(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_WRAP_T, gl::GL_CLAMP_TO_EDGE);
        return f_.glGetError() == 0 || (why = "GL error setting up buffers", false);
    }

    gl::GLuint texture(int w, int h, bool linear)
    {
        gl::GLuint t = 0; f_.glGenTextures(1, &t);
        f_.glBindTexture(gl::GL_TEXTURE_2D, t);
        f_.glTexStorage2D(gl::GL_TEXTURE_2D, 1, gl::GL_RGBA8, w, h);
        f_.glTexParameteri(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_MIN_FILTER, linear ? gl::GL_LINEAR : gl::GL_NEAREST);
        f_.glTexParameteri(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_MAG_FILTER, linear ? gl::GL_LINEAR : gl::GL_NEAREST);
        f_.glTexParameteri(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_WRAP_S, gl::GL_CLAMP_TO_EDGE);
        f_.glTexParameteri(gl::GL_TEXTURE_2D, gl::GL_TEXTURE_WRAP_T, gl::GL_CLAMP_TO_EDGE);
        return t;
    }
    bool target(gl::GLuint& fb, gl::GLuint tx, gl::GLuint stencil, std::string& why)
    {
        f_.glGenFramebuffers(1, &fb);
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, fb);
        f_.glFramebufferTexture2D(gl::GL_FRAMEBUFFER, gl::GL_COLOR_ATTACHMENT0, gl::GL_TEXTURE_2D, tx, 0);
        if (stencil) f_.glFramebufferRenderbuffer(gl::GL_FRAMEBUFFER, gl::GL_DEPTH_STENCIL_ATTACHMENT, gl::GL_RENDERBUFFER, stencil);
        if (f_.glCheckFramebufferStatus(gl::GL_FRAMEBUFFER) != gl::GL_FRAMEBUFFER_COMPLETE) { why = "framebuffer incomplete"; return false; }
        return true;
    }
    bool buildTargets(std::string& why)
    {
        txA_ = texture(W, H, true); txS_ = texture(QW, QH, true);
        txD_[0] = texture(W, H, false); txD_[1] = texture(W, H, false);
        txT_ = texture(TW, TH, false); txP_ = texture(kPackRow * kTile, PH, false);
        f_.glGenRenderbuffers(1, &rbSt_);
        f_.glBindRenderbuffer(gl::GL_RENDERBUFFER, rbSt_);
        f_.glRenderbufferStorage(gl::GL_RENDERBUFFER, gl::GL_DEPTH24_STENCIL8, W, H);
        if (!target(fbA_, txA_, rbSt_, why) || !target(fbS_, txS_, 0, why) || !target(fbD_[0], txD_[0], 0, why) || !target(fbD_[1], txD_[1], 0, why)
            || !target(fbT_, txT_, 0, why) || !target(fbP_, txP_, 0, why)) return false;
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, 0);
        f_.glDisable(gl::GL_DITHER);
        f_.glDisable(gl::GL_DEPTH_TEST);
        return f_.glGetError() == 0 || (why = "GL error setting up targets", false);
    }

    void upload(gl::GLuint vb, const std::vector<float>& v)
    {
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vb);
        f_.glBufferData(gl::GL_ARRAY_BUFFER, (gl::GLsizeiptr)(v.size() * 4), v.empty() ? nullptr : v.data(), gl::GL_STREAM_DRAW);
    }

    // a line's points with the ones that change it by less than 0.25 px left out (Douglas-Peucker),
    // then points closer than 1.5 px to the last kept one too (so three earlier segments always cover
    // a joint's neighbourhood)
    void simplify(const float* p, int n, bool closed, const float* a = nullptr)
    {
        if (closed && n > 2 && p[0] == p[2 * (n - 1)] && p[1] == p[2 * (n - 1) + 1]) --n;
        keep_.assign((size_t)n, 0);
        if (n > 0) keep_[0] = 1;
        if (n > 1) keep_[(size_t)n - 1] = 1;
        if (n > 2) dp(p, 0, n - 1);
        simp_.clear(); simpA_.clear();
        float lx = 0, ly = 0;
        for (int i = 0; i < n; ++i)
        {
            if (!keep_[(size_t)i]) continue;
            const float x = p[2 * i], y = p[2 * i + 1];
            const bool last = i == n - 1;
            if (!simp_.empty() && !last && (x - lx) * (x - lx) + (y - ly) * (y - ly) < 2.25f) continue;
            simp_.push_back(x); simp_.push_back(y); lx = x; ly = y;
            if (a) simpA_.push_back(a[i]);
        }
    }
    void dp(const float* p, int a, int b)
    {
        const float ax = p[2 * a], ay = p[2 * a + 1], bx = p[2 * b], by = p[2 * b + 1];
        const float dx = bx - ax, dy = by - ay, l2 = dx * dx + dy * dy;
        float best = 0; int bi = -1;
        for (int i = a + 1; i < b; ++i)
        {
            const float px = p[2 * i] - ax, py = p[2 * i + 1] - ay;
            float d2;
            if (l2 < 1e-6f) d2 = px * px + py * py;
            else { const float c = px * dy - py * dx; d2 = c * c / l2; }
            if (d2 > best) { best = d2; bi = i; }
        }
        if (bi >= 0 && best > 0.0625f) { keep_[(size_t)bi] = 1; dp(p, a, bi); dp(p, bi, b); }
    }

    // a command's segments into inst_, in batches by blend
    void addCmd(const ChimeraLiveCmd& d, const float* pts, std::vector<Batch>& batches, Rect& box, const float* alphas = nullptr)
    {
        if (d.kind == kFill || d.kind == kText || d.count < 2) return;
        const bool closed = d.closed != 0;
        simplify(pts + 2 * d.first, (int)d.count, closed, (alphas && (d.pad[0] & kPointAlpha)) ? alphas + d.first : nullptr);
        const int n = (int)simp_.size() / 2;
        if (n < 2) return;
        const float r = d.r / 255.0f, g = d.g / 255.0f, b = d.b / 255.0f;
        const bool clip = d.kind == kClipped;
        emitLine(n, closed, r, g, b, d.width * 0.5f, d.o0, d.o1, false, clip, batches, box);
        if (d.kind == kHot)
            emitLine(n, closed, r + (1 - r) * 0.55f, g + (1 - g) * 0.55f, b + (1 - b) * 0.55f, d.width * 0.42f * 0.5f, d.o0, d.o1, true, clip, batches, box);
    }
    void emitLine(int n, bool closed, float r, float g, float b, float hw, float o0, float o1, bool over, bool clip, std::vector<Batch>& batches, Rect& box)
    {
        const float* q = simp_.data();
        const int nseg = closed ? n : n - 1;
        // opacity along the line by length
        float total = 0;
        for (int k = 0; k < nseg; ++k) { const int j = (k + 1) % n; total += std::hypot(q[2 * j] - q[2 * k], q[2 * j + 1] - q[2 * k + 1]); }
        const int first = (int)(inst_.size() / kFloats);
        auto P = [&](int i, float& x, float& y) {
            if (i < 0) { x = kFar; y = kFar; return; }
            x = q[2 * (i % n)]; y = q[2 * (i % n) + 1];
        };
        float run = 0;
        for (int k = 0; k < nseg; ++k)
        {
            float ax, ay, bx, by; P(k, ax, ay); P(k + 1, bx, by);
            const float len = std::hypot(bx - ax, by - ay);
            const float t = total > 0 ? (run + 0.5f * len) / total : 0.0f;
            run += len;
            float v[kFloats];
            v[0] = ax; v[1] = ay; v[2] = bx; v[3] = by;
            P(k - 1, v[4], v[5]); P(k - 2, v[6], v[7]); P(k - 3, v[8], v[9]);
            // chain B: a closed line's first segments, for its last three (they come before them)
            const bool seam = closed && k >= 3 && k >= nseg - 3;
            if (seam) { P(0, v[10], v[11]); P(1, v[12], v[13]); P(2, v[14], v[15]); P(3, v[16], v[17]); }
            else { for (int i = 10; i < 18; ++i) v[i] = kFar; }
            v[18] = hw; v[19] = 0;
            v[20] = r; v[21] = g; v[22] = b; v[23] = o0 + (o1 - o0) * t;
            if (!simpA_.empty()) v[23] *= 0.5f * (simpA_[(size_t)(k % n)] + simpA_[(size_t)((k + 1) % n)]);
            inst_.insert(inst_.end(), v, v + kFloats);
            const float e = hw + 1.5f;
            box = box.unite(Rect{(int)std::floor(std::min(ax, bx) - e), (int)std::floor(std::min(ay, by) - e),
                                 (int)std::ceil(std::max(ax, bx) + e) + 1, (int)std::ceil(std::max(ay, by) + e) + 1});
        }
        const int count = (int)(inst_.size() / kFloats) - first;
        if (count <= 0) return;
        if (!batches.empty() && batches.back().over == over && batches.back().clip == clip && batches.back().first + batches.back().count == first)
            batches.back().count += count;
        else batches.push_back(Batch{over, clip, first, count});
    }

    // Before the first draw of a pass whose old picture nobody reads: a clear. Mali is a tiler, and a
    // target not cleared in the same pass is loaded back from memory into every tile before drawing.
    // On Panfrost only a clear skips that load, and only one made before the pass's first draw with
    // the scissor test off and the color mask full (both always so here); glInvalidateFramebuffer
    // skips only the write-back. The clear color stays (0, 0, 0, 0), set in render().
    void startPass() { f_.glClear(gl::GL_COLOR_BUFFER_BIT); }

    void drawBatches(const std::vector<Batch>& bs, gl::GLuint va, gl::GLuint vb)
    {
        if (bs.empty()) return;
        f_.glBindVertexArray(va);
        f_.glBindBuffer(gl::GL_ARRAY_BUFFER, vb);   // the attribute pointers below take the buffer bound now
        for (const Batch& b : bs)
        {
            if (b.clip) { if (fill_.empty()) continue; f_.glEnable(gl::GL_STENCIL_TEST); f_.glStencilFunc(gl::GL_EQUAL, 1, 1); f_.glStencilOp(gl::GL_KEEP, gl::GL_KEEP, gl::GL_KEEP); }
            else f_.glDisable(gl::GL_STENCIL_TEST);
            f_.glUniform1i(uBeamOver_, b.over ? 1 : 0);
            f_.glBlendFunc(gl::GL_ONE, b.over ? gl::GL_ONE_MINUS_SRC_ALPHA : gl::GL_ONE);
            // instanced draws start at instance 0: the batch's first segment is reached by its offset
            for (int i = 0; i < 6; ++i)
                f_.glVertexAttribPointer((gl::GLuint)(1 + i), 4, gl::GL_FLOAT, gl::GL_FALSE, kFloats * 4,
                                         reinterpret_cast<const void*>((intptr_t)(b.first * kFloats * 4 + 16 * i)));
            f_.glDrawArraysInstanced(gl::GL_TRIANGLE_STRIP, 0, 4, b.count);
        }
        f_.glDisable(gl::GL_STENCIL_TEST);
    }

    // all: read the whole picture back (a new static picture); otherwise only the tiles that changed
    void render(bool all)
    {
        const double t0 = clk();
        // the beams
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, fbA_);
        f_.glViewport(0, 0, W, H);
        f_.glClearColor(0, 0, 0, 0); f_.glClearStencil(0); f_.glStencilMask(0xFF);
        f_.glClear(gl::GL_COLOR_BUFFER_BIT | gl::GL_STENCIL_BUFFER_BIT | gl::GL_DEPTH_BUFFER_BIT);
        if (!fill_.empty())
        {
            f_.glUseProgram(pFill_);
            f_.glUniform2f(uFillSize_, (float)W, (float)H);
            f_.glColorMask(gl::GL_FALSE, gl::GL_FALSE, gl::GL_FALSE, gl::GL_FALSE);
            f_.glEnable(gl::GL_STENCIL_TEST);
            f_.glStencilFunc(gl::GL_ALWAYS, 0, 1);
            f_.glStencilOp(gl::GL_KEEP, gl::GL_KEEP, gl::GL_INVERT);
            f_.glStencilMask(1);
            f_.glBindVertexArray(vaFill_);
            f_.glDrawArrays(gl::GL_TRIANGLE_FAN, 0, (gl::GLsizei)(fill_.size() / 2));
            f_.glColorMask(gl::GL_TRUE, gl::GL_TRUE, gl::GL_TRUE, gl::GL_TRUE);
            f_.glDisable(gl::GL_STENCIL_TEST);
        }
        f_.glUseProgram(pBeam_);
        f_.glUniform2f(uBeamSize_, (float)W, (float)H);
        f_.glEnable(gl::GL_BLEND);
        f_.glBlendEquation(maxBlend_ ? gl::GL_MAX : gl::GL_FUNC_ADD);
        drawBatches(statBatches_, vaStatic_, vbStatic_);
        drawBatches(movBatches_, vaMoving_, vbMoving_);
        if (!text_.empty())
        {
            f_.glBlendEquation(gl::GL_FUNC_ADD);
            f_.glUseProgram(pText_);
            f_.glUniform2f(uTextSize_, (float)W, (float)H);
            f_.glUniform1f(uTextSpread_, (float)font::kSpread);
            f_.glActiveTexture(gl::GL_TEXTURE0);
            f_.glBindTexture(gl::GL_TEXTURE_2D, txAtlas_);
            f_.glUniform1i(uTextAtlas_, 0);
            f_.glBlendFunc(gl::GL_ONE, gl::GL_ONE_MINUS_SRC_ALPHA);
            f_.glBindVertexArray(vaText_);
            f_.glDrawArraysInstanced(gl::GL_TRIANGLE_STRIP, 0, 4, (gl::GLsizei)(text_.size() / kTextFloats));
        }
        f_.glDisable(gl::GL_BLEND);
        {
            const gl::GLenum att[] = {gl::GL_DEPTH_STENCIL_ATTACHMENT};
            f_.glInvalidateFramebuffer(gl::GL_FRAMEBUFFER, 1, att);   // a tiler need not write the stencil out
        }
        // the small picture
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, fbS_);
        f_.glViewport(0, 0, QW, QH);
        startPass();
        f_.glUseProgram(pDown_);
        f_.glActiveTexture(gl::GL_TEXTURE0);
        f_.glBindTexture(gl::GL_TEXTURE_2D, txA_);
        f_.glUniform1i(uDownSrc_, 0);
        f_.glUniform2f(uDownSize_, (float)W, (float)H);
        f_.glBindVertexArray(vaQuad_);
        f_.glDrawArrays(gl::GL_TRIANGLE_STRIP, 0, 4);
        // the picture with its glow
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, fbD_[cur_]);
        f_.glViewport(0, 0, W, H);
        startPass();
        f_.glUseProgram(pFinal_);
        f_.glActiveTexture(gl::GL_TEXTURE0);
        f_.glBindTexture(gl::GL_TEXTURE_2D, txA_);
        f_.glActiveTexture(gl::GL_TEXTURE0 + 1);
        f_.glBindTexture(gl::GL_TEXTURE_2D, txS_);
        f_.glUniform1i(uFinPic_, 0); f_.glUniform1i(uFinSmall_, 1);
        f_.glUniform2f(uFinSize_, (float)QW, (float)QH);
        f_.glDrawArrays(gl::GL_TRIANGLE_STRIP, 0, 4);
        f_.glActiveTexture(gl::GL_TEXTURE0);
        f_.glBindVertexArray(0);
        const double t1 = clk();
        // read back what changed (row y of the target is row y of the picture)
        f_.glPixelStorei(gl::GL_PACK_ALIGNMENT, 4);
        if (all)
        {
            f_.glReadPixels(0, 0, W, H, gl::GL_RGBA, gl::GL_UNSIGNED_BYTE, pic.data());
            std::fill(dirtyTiles.begin(), dirtyTiles.end(), 1);
            dirty = Rect{0, 0, W, H};
            readPx = (long)W * H;
        }
        else if (tiles) readChanged();
        else
        {
            f_.glReadPixels(0, 0, W, H, gl::GL_RGBA, gl::GL_UNSIGNED_BYTE, pic.data());
            std::fill(dirtyTiles.begin(), dirtyTiles.end(), 1);
            dirty = Rect{0, 0, W, H};
            readPx = (long)W * H;
        }
        cur_ ^= 1;
        f_.glBindFramebuffer(gl::GL_FRAMEBUFFER, 0);
        glError = f_.glGetError();
        tSubmit = t1 - t0;
        tRead = clk() - t1;
    }
};

#else
// not Linux (the desktop test on Windows): no GPU path
class GpuRaster
{
public:
    int W = 0, H = 0;
    std::vector<uint32_t> pic;
    static constexpr int kTile = 8;
    int TW = 0, TH = 0;
    std::vector<uint8_t> dirtyTiles;
    Rect dirty;
    long readPx = 0;
    std::string renderer;
    double tBuild = 0, tSubmit = 0, tRead = 0; int segs = 0;
    unsigned glError = 0;
    bool init(int, int, bool, std::string& why) { why = "no GPU path on this system"; return false; }
    void shutdown() {}
    void buildStatic(const ChimeraLiveCmd*, int, const float*) {}
    void frame(const ChimeraLiveCmd*, int, const float*, const float* = nullptr, bool = false) {}
};
#endif

} // namespace lf
