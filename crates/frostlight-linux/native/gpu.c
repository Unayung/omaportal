// Shows decoded pictures without a detour. SDL uploads planes in a format that
// Mesa converts on the CPU, leaves out a quarter of the color's position, can't
// take a picture that is in video memory already and knows no 4:4:4. So this
// borrows SDL's OpenGL context to draw them into a texture that SDL shows.
#define SDL_USE_BUILTIN_OPENGL_DEFINITIONS
#include <SDL3/SDL.h>
#include <SDL3/SDL_egl.h>
#include <SDL3/SDL_opengles2.h>
#include <libavutil/frame.h>
#include <libavutil/hwcontext_drm.h>
#include <libavutil/pixfmt.h>

// Not part of OpenGL ES 2, but of everything newer, with the same numbers.
enum { R8 = 0x8229, RED = 0x1903, ROW_LENGTH = 0x0CF2 };

static const uint64_t NO_MODIFIER = 0x00ffffffffffffff;

#define FUNCTIONS(F)                                                                                    \
    F(PFNGLACTIVETEXTUREPROC, ActiveTexture)                                                            \
    F(PFNGLATTACHSHADERPROC, AttachShader)                                                              \
    F(PFNGLBINDATTRIBLOCATIONPROC, BindAttribLocation)                                                  \
    F(PFNGLBINDBUFFERPROC, BindBuffer)                                                                  \
    F(PFNGLBINDTEXTUREPROC, BindTexture)                                                                \
    F(PFNGLBUFFERDATAPROC, BufferData)                                                                  \
    F(PFNGLCOMPILESHADERPROC, CompileShader)                                                            \
    F(PFNGLCREATEPROGRAMPROC, CreateProgram)                                                            \
    F(PFNGLCREATESHADERPROC, CreateShader)                                                              \
    F(PFNGLDELETESHADERPROC, DeleteShader)                                                              \
    F(PFNGLDISABLEPROC, Disable)                                                                        \
    F(PFNGLDISABLEVERTEXATTRIBARRAYPROC, DisableVertexAttribArray)                                      \
    F(PFNGLDRAWARRAYSPROC, DrawArrays)                                                                  \
    F(PFNGLENABLEVERTEXATTRIBARRAYPROC, EnableVertexAttribArray)                                        \
    F(PFNGLGENBUFFERSPROC, GenBuffers)                                                                  \
    F(PFNGLGENTEXTURESPROC, GenTextures)                                                                \
    F(PFNGLGETERRORPROC, GetError)                                                                      \
    F(PFNGLGETPROGRAMIVPROC, GetProgramiv)                                                              \
    F(PFNGLGETSTRINGPROC, GetString)                                                                    \
    F(PFNGLGETUNIFORMLOCATIONPROC, GetUniformLocation)                                                  \
    F(PFNGLGETVERTEXATTRIBIVPROC, GetVertexAttribiv)                                                    \
    F(PFNGLLINKPROGRAMPROC, LinkProgram)                                                                \
    F(PFNGLPIXELSTOREIPROC, PixelStorei)                                                                \
    F(PFNGLSHADERSOURCEPROC, ShaderSource)                                                              \
    F(PFNGLTEXIMAGE2DPROC, TexImage2D)                                                                  \
    F(PFNGLTEXPARAMETERIPROC, TexParameteri)                                                            \
    F(PFNGLTEXSUBIMAGE2DPROC, TexSubImage2D)                                                            \
    F(PFNGLUNIFORM1IPROC, Uniform1i)                                                                    \
    F(PFNGLUNIFORM2FPROC, Uniform2f)                                                                    \
    F(PFNGLUNIFORM3FPROC, Uniform3f)                                                                    \
    F(PFNGLUNIFORMMATRIX3FVPROC, UniformMatrix3fv)                                                      \
    F(PFNGLUSEPROGRAMPROC, UseProgram)                                                                  \
    F(PFNGLVERTEXATTRIBPOINTERPROC, VertexAttribPointer)                                                \
    F(PFNGLVIEWPORTPROC, Viewport)

enum { HELD = 3 };

typedef struct {
    SDL_Renderer *renderer;
#define FIELD(type, name) type name;
    FUNCTIONS(FIELD)
#undef FIELD
    GLuint program, corners, planes[3], surfaces[2];
    GLint shift, paired, black, matrix;
    int width, height, chromaWidth, chromaHeight;
    // Null unless pictures in video memory can be used as they are.
    EGLDisplay display;
    PFNEGLCREATEIMAGEKHRPROC createImage;
    PFNEGLDESTROYIMAGEKHRPROC destroyImage;
    PFNGLEGLIMAGETARGETTEXTURE2DOESPROC useImage;
    bool modifiers;
    // The decoder must not reuse them while the GPU still reads.
    AVFrame *held[HELD];
    int next;
} Gpu;

static const char *vertex = "attribute vec2 corner;\n"
                            "varying vec2 at;\n"
                            "void main() {\n"
                            "    at = corner;\n"
                            "    gl_Position = vec4(corner * 2. - 1., 0., 1.);\n"
                            "}\n";
static const char *fragment =
    "varying vec2 at;\n"
    "uniform sampler2D y, u, v;\n"
    "uniform vec2 shift;\n"
    "uniform bool paired;\n"
    "uniform vec3 black;\n"
    "uniform mat3 matrix;\n"
    "void main() {\n"
    "    vec2 c = at + shift;\n"
    "    vec2 color = paired ? texture2D(u, c).rg : vec2(texture2D(u, c).r, texture2D(v, c).r);\n"
    "    gl_FragColor = vec4(matrix * (vec3(texture2D(y, at).r, color) - black), 1.);\n"
    "}\n";

static bool compile(Gpu *g, bool es) {
    g->program = g->CreateProgram();
    const GLenum kinds[] = {GL_VERTEX_SHADER, GL_FRAGMENT_SHADER};
    for (int i = 0; i < 2; ++i) {
        const char *text[] = {es ? "#version 100\nprecision highp float;\n" : "#version 120\n",
                              i ? fragment : vertex};
        GLuint shader = g->CreateShader(kinds[i]);
        g->ShaderSource(shader, 2, text, NULL);
        g->CompileShader(shader);
        g->AttachShader(g->program, shader);
        g->DeleteShader(shader);
    }
    g->BindAttribLocation(g->program, 0, "corner");
    g->LinkProgram(g->program);
    GLint linked = 0;
    g->GetProgramiv(g->program, GL_LINK_STATUS, &linked);
    if (!linked)
        return false;
    g->shift = g->GetUniformLocation(g->program, "shift");
    g->paired = g->GetUniformLocation(g->program, "paired");
    g->black = g->GetUniformLocation(g->program, "black");
    g->matrix = g->GetUniformLocation(g->program, "matrix");
    g->UseProgram(g->program);
    const char *names[] = {"y", "u", "v"};
    for (int i = 0; i < 3; ++i)
        g->Uniform1i(g->GetUniformLocation(g->program, names[i]), i);
    g->UseProgram(0);
    return true;
}

static void findImports(Gpu *g) {
    PFNEGLQUERYSTRINGPROC query = (PFNEGLQUERYSTRINGPROC)SDL_EGL_GetProcAddress("eglQueryString");
    EGLDisplay display = SDL_EGL_GetCurrentDisplay();
    const char *can = query && display ? query(display, EGL_EXTENSIONS) : NULL;
    if (!can || !SDL_strstr(can, "EGL_EXT_image_dma_buf_import") ||
        !SDL_GL_ExtensionSupported("GL_OES_EGL_image"))
        return;
    g->createImage = (PFNEGLCREATEIMAGEKHRPROC)SDL_EGL_GetProcAddress("eglCreateImageKHR");
    g->destroyImage = (PFNEGLDESTROYIMAGEKHRPROC)SDL_EGL_GetProcAddress("eglDestroyImageKHR");
    g->useImage =
        (PFNGLEGLIMAGETARGETTEXTURE2DOESPROC)SDL_GL_GetProcAddress("glEGLImageTargetTexture2DOES");
    g->modifiers = SDL_strstr(can, "EGL_EXT_image_dma_buf_import_modifiers") != NULL;
    if (g->createImage && g->destroyImage && g->useImage)
        g->display = display;
}

static void sample(Gpu *g, GLuint texture, GLint filter) {
    g->BindTexture(GL_TEXTURE_2D, texture);
    g->TexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MIN_FILTER, filter);
    g->TexParameteri(GL_TEXTURE_2D, GL_TEXTURE_MAG_FILTER, filter);
    g->TexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_S, GL_CLAMP_TO_EDGE);
    g->TexParameteri(GL_TEXTURE_2D, GL_TEXTURE_WRAP_T, GL_CLAMP_TO_EDGE);
}

void frostlight_gpu_free(Gpu *g) {
    // The rest goes with SDL's context.
    for (int i = 0; i < HELD; ++i)
        av_frame_free(&g->held[i]);
    SDL_free(g);
}

// Null if SDL draws with something else. Call it right after creating the renderer.
Gpu *frostlight_gpu(SDL_Renderer *renderer) {
    const char *name = SDL_GetRendererName(renderer);
    bool es = name && !SDL_strcmp(name, "opengles2");
    if (!name || (!es && SDL_strcmp(name, "opengl")) || !SDL_GL_GetCurrentContext())
        return NULL;
    Gpu *g = SDL_calloc(1, sizeof(*g));
    if (!g)
        return NULL;
    g->renderer = renderer;
    bool complete = true;
#define LOAD(type, name) complete &= (g->name = (type)SDL_GL_GetProcAddress("gl" #name)) != NULL;
    FUNCTIONS(LOAD)
#undef LOAD
    const char *version = complete ? (const char *)g->GetString(GL_VERSION) : NULL;
    int major = 0;
    if (!version || SDL_sscanf(version, es ? "OpenGL ES %d" : "%d", &major) != 1 || major < 3 ||
        !compile(g, es)) {
        frostlight_gpu_free(g);
        return NULL;
    }
    // One triangle covers it all.
    const GLfloat corners[] = {0, 0, 2, 0, 0, 2};
    g->GenBuffers(1, &g->corners);
    g->BindBuffer(GL_ARRAY_BUFFER, g->corners);
    g->BufferData(GL_ARRAY_BUFFER, sizeof(corners), corners, GL_STATIC_DRAW);
    g->BindBuffer(GL_ARRAY_BUFFER, 0);
    g->GenTextures(3, g->planes);
    g->GenTextures(2, g->surfaces);
    for (int i = 0; i < 3; ++i)
        sample(g, g->planes[i], i ? GL_LINEAR : GL_NEAREST);
    for (int i = 0; i < 2; ++i)
        sample(g, g->surfaces[i], i ? GL_LINEAR : GL_NEAREST);
    g->BindTexture(GL_TEXTURE_2D, 0);
    findImports(g);
    SDL_FlushRenderer(renderer);
    return g;
}

bool frostlight_gpu_imports(const Gpu *g) { return g->display != NULL; }

static bool uploadPlanes(Gpu *g, const AVFrame *frame, int cw, int ch) {
    bool fresh = g->width != frame->width || g->height != frame->height || g->chromaWidth != cw ||
                 g->chromaHeight != ch;
    g->width = frame->width;
    g->height = frame->height;
    g->chromaWidth = cw;
    g->chromaHeight = ch;
    g->PixelStorei(GL_UNPACK_ALIGNMENT, 1);
    for (int i = 0; i < 3; ++i) {
        int w = i ? cw : frame->width, h = i ? ch : frame->height;
        g->ActiveTexture(GL_TEXTURE0 + i);
        g->BindTexture(GL_TEXTURE_2D, g->planes[i]);
        g->PixelStorei(ROW_LENGTH, 0);
        if (fresh)
            g->TexImage2D(GL_TEXTURE_2D, 0, R8, w, h, 0, RED, GL_UNSIGNED_BYTE, NULL);
        g->PixelStorei(ROW_LENGTH, frame->linesize[i]);
        g->TexSubImage2D(GL_TEXTURE_2D, 0, 0, 0, w, h, RED, GL_UNSIGNED_BYTE, frame->data[i]);
    }
    g->PixelStorei(ROW_LENGTH, 0);
    return true;
}

static bool importSurface(Gpu *g, const AVFrame *frame) {
    const AVDRMFrameDescriptor *desc = (const AVDRMFrameDescriptor *)frame->data[0];
    if (!g->display || desc->nb_layers != 2)
        return false;
    for (int i = 0; i < 2; ++i) {
        const AVDRMLayerDescriptor *layer = &desc->layers[i];
        const AVDRMPlaneDescriptor *plane = &layer->planes[0];
        const AVDRMObjectDescriptor *object = &desc->objects[plane->object_index];
        if (layer->nb_planes != 1)
            return false;
        EGLint attributes[] = {
            EGL_WIDTH,
            i ? frame->width / 2 : frame->width,
            EGL_HEIGHT,
            i ? frame->height / 2 : frame->height,
            EGL_LINUX_DRM_FOURCC_EXT,
            (EGLint)layer->format,
            EGL_DMA_BUF_PLANE0_FD_EXT,
            object->fd,
            EGL_DMA_BUF_PLANE0_OFFSET_EXT,
            (EGLint)plane->offset,
            EGL_DMA_BUF_PLANE0_PITCH_EXT,
            (EGLint)plane->pitch,
            EGL_NONE,
            EGL_NONE,
            EGL_NONE,
            EGL_NONE,
            EGL_NONE,
        };
        if (g->modifiers && object->format_modifier != NO_MODIFIER) {
            attributes[12] = EGL_DMA_BUF_PLANE0_MODIFIER_LO_EXT;
            attributes[13] = (EGLint)(object->format_modifier & 0xffffffff);
            attributes[14] = EGL_DMA_BUF_PLANE0_MODIFIER_HI_EXT;
            attributes[15] = (EGLint)(object->format_modifier >> 32);
        }
        EGLImageKHR image =
            g->createImage(g->display, EGL_NO_CONTEXT, EGL_LINUX_DMA_BUF_EXT, NULL, attributes);
        if (!image)
            return false;
        g->ActiveTexture(GL_TEXTURE0 + i);
        g->BindTexture(GL_TEXTURE_2D, g->surfaces[i]);
        g->useImage(GL_TEXTURE_2D, image);
        // The texture keeps what it needs.
        g->destroyImage(g->display, image);
    }
    av_frame_free(&g->held[g->next]);
    g->held[g->next] = av_frame_clone(frame);
    g->next = (g->next + 1) % HELD;
    return true;
}

static void describe(Gpu *g, const AVFrame *frame, bool paired, int cw, int ch) {
    bool full = frame->color_range == AVCOL_RANGE_JPEG;
    float y = full ? 1.f : 255.f / 219, c = full ? 1.f : 255.f / 224;
    bool hd = frame->colorspace == AVCOL_SPC_BT709;
    float rv = hd ? 1.5748f : 1.402f, gu = hd ? .1873f : .3441f, gv = hd ? .4681f : .7141f,
          bu = hd ? 1.8556f : 1.772f;
    const GLfloat matrix[] = {y, y, y, 0, -gu * c, bu * c, rv * c, -gv * c, 0};
    g->UniformMatrix3fv(g->matrix, 1, GL_FALSE, matrix);
    g->Uniform3f(g->black, full ? 0 : 16 / 255.f, 128 / 255.f, 128 / 255.f);
    g->Uniform1i(g->paired, paired);
    // The Mac takes the color of four pixels at the first one, but textures
    // have it in the middle. Half a pixel off, colored text gets a fringe.
    bool small = cw < frame->width;
    g->Uniform2f(g->shift, small ? .25f / cw : 0, small ? .25f / ch : 0);
}

// The target is a texture of the same size. False leaves it to SDL.
bool frostlight_gpu_draw(Gpu *g, SDL_Texture *target, const AVFrame *frame) {
    bool surface = frame->format == AV_PIX_FMT_DRM_PRIME;
    bool sharp = frame->format == AV_PIX_FMT_YUV444P;
    int w = frame->width, h = frame->height;
    int cw = sharp ? w : (w + 1) / 2, ch = sharp ? h : (h + 1) / 2;
    if ((!surface && !sharp && frame->format != AV_PIX_FMT_YUV420P) ||
        !SDL_SetRenderTarget(g->renderer, target))
        return false;
    while (g->GetError() != GL_NO_ERROR)
        ;
    bool drawn = surface ? importSurface(g, frame) : uploadPlanes(g, frame, cw, ch);
    if (drawn) {
        g->UseProgram(g->program);
        describe(g, frame, surface, cw, ch);
        g->Disable(GL_BLEND);
        g->Disable(GL_SCISSOR_TEST);
        g->Viewport(0, 0, w, h);
        GLint used = 0;
        g->GetVertexAttribiv(0, GL_VERTEX_ATTRIB_ARRAY_ENABLED, &used);
        g->BindBuffer(GL_ARRAY_BUFFER, g->corners);
        g->EnableVertexAttribArray(0);
        g->VertexAttribPointer(0, 2, GL_FLOAT, GL_FALSE, 0, NULL);
        g->DrawArrays(GL_TRIANGLES, 0, 3);
        if (!used)
            g->DisableVertexAttribArray(0);
        g->BindBuffer(GL_ARRAY_BUFFER, 0);
        g->UseProgram(0);
        drawn = g->GetError() == GL_NO_ERROR;
    }
    for (int i = 2; i >= 0; --i) {
        g->ActiveTexture(GL_TEXTURE0 + i);
        g->BindTexture(GL_TEXTURE_2D, 0);
    }
    // Back to the window, and SDL forgets what it knew about the context.
    return SDL_SetRenderTarget(g->renderer, NULL) && SDL_FlushRenderer(g->renderer) && drawn;
}
