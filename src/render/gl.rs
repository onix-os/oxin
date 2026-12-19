//! The GLES2 calls the renderer makes, and its shader programs. Only what is
//! used is declared; libGLESv2 is already linked (see build.rs).
//!
//! The shaders are wlroots' own (`render/gles2/shaders`), so a frame drawn
//! here matches one wlroots draws — plus rounded corners for window
//! textures, cut in the same draw (no extra pass, no copy).

use std::collections::hash_map::Entry;
use std::collections::HashMap;
use std::ffi::CString;
use std::os::raw::{c_char, c_void};

pub(crate) type GLuint = u32;
pub(crate) type GLint = i32;
pub(crate) type GLenum = u32;

pub(crate) const TEXTURE_EXTERNAL_OES: GLenum = 0x8D65;
const TEXTURE0: GLenum = 0x84C0;
const TEXTURE_MAG_FILTER: GLenum = 0x2800;
const TEXTURE_MIN_FILTER: GLenum = 0x2801;
const NEAREST: GLint = 0x2600;
const LINEAR: GLint = 0x2601;
const BLEND: GLenum = 0x0BE2;
const FLOAT: GLenum = 0x1406;
const TRIANGLES: GLenum = 0x0004;
const FRAGMENT_SHADER: GLenum = 0x8B30;
const VERTEX_SHADER: GLenum = 0x8B31;
const COMPILE_STATUS: GLenum = 0x8B81;
const LINK_STATUS: GLenum = 0x8B82;
pub(crate) const TEXTURE_2D: GLenum = 0x0DE1;
const TEXTURE_WRAP_S: GLenum = 0x2802;
const TEXTURE_WRAP_T: GLenum = 0x2803;
const CLAMP_TO_EDGE: GLint = 0x812F;
const RGBA: GLenum = 0x1908;
const UNSIGNED_BYTE: GLenum = 0x1401;
const FRAMEBUFFER: GLenum = 0x8D40;
const FRAMEBUFFER_BINDING: GLenum = 0x8CA6;
const FRAMEBUFFER_COMPLETE: GLenum = 0x8CD5;
const COLOR_ATTACHMENT0: GLenum = 0x8CE0;
const COLOR_BUFFER_BIT: u32 = 0x4000;
const SCISSOR_TEST: GLenum = 0x0C11;
const HIGH_FLOAT: GLenum = 0x8DF2;

extern "C" {
    fn glActiveTexture(texture: GLenum);
    fn glBindFramebuffer(target: GLenum, framebuffer: GLuint);
    fn glCheckFramebufferStatus(target: GLenum) -> GLenum;
    fn glClear(mask: u32);
    fn glClearColor(r: f32, g: f32, b: f32, a: f32);
    fn glDeleteFramebuffers(n: i32, framebuffers: *const GLuint);
    fn glDeleteTextures(n: i32, textures: *const GLuint);
    fn glFramebufferTexture2D(
        target: GLenum,
        attachment: GLenum,
        textarget: GLenum,
        texture: GLuint,
        level: GLint,
    );
    fn glGenFramebuffers(n: i32, framebuffers: *mut GLuint);
    fn glGetIntegerv(pname: GLenum, out: *mut GLint);
    fn glGetShaderPrecisionFormat(
        shader: GLenum,
        precision: GLenum,
        range: *mut GLint,
        out: *mut GLint,
    );
    fn glUniform3f(loc: GLint, a: f32, b: f32, c: f32);
    fn glViewport(x: GLint, y: GLint, width: i32, height: i32);
    fn glAttachShader(program: GLuint, shader: GLuint);
    fn glBindTexture(target: GLenum, texture: GLuint);
    fn glCompileShader(shader: GLuint);
    fn glCreateProgram() -> GLuint;
    fn glCreateShader(kind: GLenum) -> GLuint;
    fn glDeleteProgram(program: GLuint);
    fn glDeleteShader(shader: GLuint);
    fn glDisable(cap: GLenum);
    fn glDisableVertexAttribArray(index: GLuint);
    fn glDrawArrays(mode: GLenum, first: GLint, count: i32);
    fn glEnable(cap: GLenum);
    fn glEnableVertexAttribArray(index: GLuint);
    fn glGenTextures(n: i32, textures: *mut GLuint);
    fn glGetAttribLocation(program: GLuint, name: *const c_char) -> GLint;
    fn glGetProgramInfoLog(program: GLuint, size: i32, len: *mut i32, log: *mut c_char);
    fn glGetProgramiv(program: GLuint, pname: GLenum, out: *mut GLint);
    fn glGetShaderInfoLog(shader: GLuint, size: i32, len: *mut i32, log: *mut c_char);
    fn glGetShaderiv(shader: GLuint, pname: GLenum, out: *mut GLint);
    fn glGetUniformLocation(program: GLuint, name: *const c_char) -> GLint;
    fn glLinkProgram(program: GLuint);
    fn glShaderSource(shader: GLuint, n: i32, src: *const *const c_char, len: *const GLint);
    fn glTexImage2D(
        target: GLenum,
        level: GLint,
        internal: GLint,
        width: i32,
        height: i32,
        border: GLint,
        format: GLenum,
        kind: GLenum,
        pixels: *const c_void,
    );
    fn glTexParameteri(target: GLenum, pname: GLenum, param: GLint);
    fn glUniform1f(loc: GLint, v: f32);
    fn glUniform1i(loc: GLint, v: GLint);
    fn glUniform2f(loc: GLint, a: f32, b: f32);
    fn glUniform4f(loc: GLint, a: f32, b: f32, c: f32, d: f32);
    fn glUniformMatrix3fv(loc: GLint, n: i32, transpose: u8, m: *const f32);
    fn glUseProgram(program: GLuint);
    fn glVertexAttribPointer(
        index: GLuint,
        size: GLint,
        kind: GLenum,
        normalized: u8,
        stride: i32,
        ptr: *const c_void,
    );
}

const COMMON_VERT: &str = "
uniform mat3 proj;
uniform mat3 tex_proj;
attribute vec2 pos;
varying vec2 v_texcoord;

void main() {
	vec3 pos3 = vec3(pos, 1.0);
	gl_Position = vec4(pos3 * proj, 1.0);
	v_texcoord = (pos3 * tex_proj).xy;
}
";

/// The texture vertex shader also hands each fragment its position relative
/// to the centre of the box being rounded, in buffer pixels. Measured from
/// the centre and kept in a varying, never from `gl_FragCoord` (mediump in
/// GLES2): where mediump is half-float, positions far from the origin lose
/// whole pixels and the four arcs stop being mirror images.
const TEX_VERT: &str = "
uniform mat3 proj;
uniform mat3 tex_proj;
uniform vec4 round_frame;
attribute vec2 pos;
varying vec2 v_texcoord;
varying vec2 v_round;

void main() {
	vec3 pos3 = vec3(pos, 1.0);
	gl_Position = vec4(pos3 * proj, 1.0);
	v_texcoord = (pos3 * tex_proj).xy;
	v_round = round_frame.xy + pos * round_frame.zw;
}
";

const PRECISION: &str = "
#ifdef GL_FRAGMENT_PRECISION_HIGH
precision highp float;
#else
precision mediump float;
#endif
";

const QUAD_FRAG: &str = "
uniform vec4 color;

void main() {
	gl_FragColor = color;
}
";

/// The texture shaders differ only in the sampler and in whether the
/// texture's alpha counts; `{sampler}` and `{sample}` are filled in.
///
/// `tone` changes a window's colours while it switches off or on like a
/// tube (`crate::anim::Look`): `x` its brightness, darker below 1 and washed
/// towards white above it, all white at 2; `y` how much every other line of
/// `z` buffer pixels is darkened; `w` 1 when those lines run along the
/// buffer's rows, 0 when the output is on its side and they run down it.
/// Lines are counted from the window's centre (`v_round`), as the corners
/// are. As it is, `tone` is (1, 0, 1, 1) and nothing changes.
///
/// With `radius` above 0 the texture is cut to the rounded box of half-size
/// `round_half`: anything outside the box (a client-drawn shadow) goes, the
/// straight edges stay as sharp as the pixel grid they sit on, and only the
/// arcs are antialiased — each pixel covered by as much of it as lies
/// inside. Border corners (src/border.rs) reach under that arc, so no gap
/// shows between the two.
const TEX_FRAG: &str = "
varying vec2 v_texcoord;
varying vec2 v_round;
uniform {sampler} tex;
uniform float alpha;
uniform vec2 round_half;
uniform float radius;
uniform vec4 tone;

void main() {
	vec4 color = {sample} * alpha;
	if (tone.x != 1.0 || tone.y > 0.0) {
		if (tone.x > 1.0) {
			color.rgb = mix(color.rgb, vec3(color.a), min(tone.x - 1.0, 1.0));
		} else {
			color.rgb *= tone.x;
		}
		float along = tone.w > 0.5 ? v_round.y : v_round.x;
		color.rgb *= 1.0 - 0.5 * tone.y * mod(floor(along / tone.z), 2.0);
	}
	if (radius > 0.0) {
		vec2 p = abs(v_round);
		if (p.x > round_half.x || p.y > round_half.y) {
			color = vec4(0.0);
		} else {
			vec2 q = p - round_half + radius;
			if (q.x > 0.0 && q.y > 0.0) {
				color *= clamp(radius + 0.5 - length(q), 0.0, 1.0);
			}
		}
	}
	gl_FragColor = color;
}
";

/// Many quads from one texture in one draw (`draw_batch`): each vertex
/// brings its place in buffer pixels, where it is in the texture, and a
/// colour (premultiplied). The rain's glyphs (`kine::effects::rain`) take
/// the colour where the glyph is; a window's pieces (`kine::effects::
/// dissolve`) are drawn as they are, at the colour's strength.
const BATCH_VERT: &str = "
uniform mat3 proj;
attribute vec2 pos;
attribute vec2 uv;
attribute vec4 color;
varying vec2 v_uv;
varying vec4 v_color;

void main() {
	gl_Position = vec4(vec3(pos, 1.0) * proj, 1.0);
	v_uv = uv;
	v_color = color;
}
";

const GLYPH_FRAG: &str = "
varying vec2 v_uv;
varying vec4 v_color;
uniform sampler2D tex;

void main() {
	gl_FragColor = v_color * texture2D(tex, v_uv).a;
}
";

const PIECES_FRAG: &str = "
varying vec2 v_uv;
varying vec4 v_color;
uniform sampler2D tex;

void main() {
	gl_FragColor = texture2D(tex, v_uv) * v_color;
}
";

/// A window burning away like paper (`kine::effects::ember`), drawn from the
/// texture it was drawn into (`Captures`): kine's GLSL says, for each pixel,
/// where in the window to take it from (the burnt part drifts up), how much
/// of it is left, and how hot it glows; the glow tints it with kine's ember
/// colours. `burn` is how far it is, the seed, the noise's scale and the
/// burning rim's width; `drift` the way the burn runs, and how far it lifts.
/// kine's noise needs highp floats (`AnimStyle::needs_highp_shader`).
const EMBER_FRAG: &str = "
varying vec2 v_texcoord;
uniform sampler2D tex;
uniform float alpha;
uniform vec4 burn;
uniform vec3 drift;

void main() {
	vec4 e = kine_ember(v_texcoord, burn.x, burn.y, burn.z, burn.w, drift.xy, drift.z);
	vec4 color = texture2D(tex, e.xy) * e.z;
	color.rgb = mix(color.rgb, kine_ember_ramp(e.w) * color.a, e.w);
	gl_FragColor = color * alpha;
}
";

/// A compiled batch program (`BATCH_VERT`).
pub(crate) struct BatchProgram {
    program: GLuint,
    proj: GLint,
    tex: GLint,
    pos: GLuint,
    uv: GLuint,
    color: GLuint,
}

/// The compiled ember program (`EMBER_FRAG`).
pub(crate) struct EmberProgram {
    program: GLuint,
    proj: GLint,
    tex_proj: GLint,
    tex: GLint,
    alpha: GLint,
    burn: GLint,
    drift: GLint,
    pos: GLuint,
}

/// A compiled solid-colour program.
pub(crate) struct QuadProgram {
    program: GLuint,
    proj: GLint,
    color: GLint,
    pos: GLuint,
}

/// A compiled texture program.
pub(crate) struct TexProgram {
    program: GLuint,
    proj: GLint,
    tex_proj: GLint,
    tex: GLint,
    alpha: GLint,
    round_frame: GLint,
    round_half: GLint,
    radius: GLint,
    tone: GLint,
    pos: GLuint,
}

/// Every program the renderer draws with. `external` is `None` on a driver
/// without `GL_OES_EGL_image_external`; textures that need it are then left
/// out (wlroots only hands those over where the extension exists). `ember`
/// is `None` on a GPU without highp floats in fragment shaders, such as the
/// PinePhone's Mali-400: a window burning away fades instead. `atlas` is the
/// rain's glyphs, which `glyphs` draws from.
pub(crate) struct Programs {
    pub quad: QuadProgram,
    pub rgba: TexProgram,
    pub rgbx: TexProgram,
    pub external: Option<TexProgram>,
    pub glyphs: BatchProgram,
    pub atlas: GLuint,
    pub pieces: BatchProgram,
    pub ember: Option<EmberProgram>,
}

unsafe fn compile(kind: GLenum, src: &str) -> Result<GLuint, String> {
    let shader = glCreateShader(kind);
    let src = CString::new(src).map_err(|e| e.to_string())?;
    glShaderSource(shader, 1, &src.as_ptr(), std::ptr::null());
    glCompileShader(shader);
    let mut ok = 0;
    glGetShaderiv(shader, COMPILE_STATUS, &mut ok);
    if ok == 0 {
        let mut log = vec![0 as c_char; 1024];
        glGetShaderInfoLog(
            shader,
            log.len() as i32,
            std::ptr::null_mut(),
            log.as_mut_ptr(),
        );
        glDeleteShader(shader);
        let log = std::ffi::CStr::from_ptr(log.as_ptr()).to_string_lossy();
        return Err(format!("shader compile failed: {log}"));
    }
    Ok(shader)
}

unsafe fn link(vert: &str, frag: &str) -> Result<GLuint, String> {
    let vert = compile(VERTEX_SHADER, vert)?;
    let frag = match compile(FRAGMENT_SHADER, frag) {
        Ok(f) => f,
        Err(e) => {
            glDeleteShader(vert);
            return Err(e);
        }
    };
    let program = glCreateProgram();
    glAttachShader(program, vert);
    glAttachShader(program, frag);
    glLinkProgram(program);
    glDeleteShader(vert);
    glDeleteShader(frag);
    let mut ok = 0;
    glGetProgramiv(program, LINK_STATUS, &mut ok);
    if ok == 0 {
        let mut log = vec![0 as c_char; 1024];
        glGetProgramInfoLog(
            program,
            log.len() as i32,
            std::ptr::null_mut(),
            log.as_mut_ptr(),
        );
        glDeleteProgram(program);
        let log = std::ffi::CStr::from_ptr(log.as_ptr()).to_string_lossy();
        return Err(format!("program link failed: {log}"));
    }
    Ok(program)
}

unsafe fn uniform(program: GLuint, name: &str) -> GLint {
    let name = CString::new(name).unwrap();
    glGetUniformLocation(program, name.as_ptr())
}

unsafe fn attrib(program: GLuint, name: &str) -> GLuint {
    let name = CString::new(name).unwrap();
    glGetAttribLocation(program, name.as_ptr()) as GLuint
}

unsafe fn tex_program(extension: &str, sampler: &str, sample: &str) -> Result<TexProgram, String> {
    let frag = format!(
        "{extension}{PRECISION}{}",
        TEX_FRAG
            .replace("{sampler}", sampler)
            .replace("{sample}", sample)
    );
    let program = link(TEX_VERT, &frag)?;
    Ok(TexProgram {
        program,
        proj: uniform(program, "proj"),
        tex_proj: uniform(program, "tex_proj"),
        tex: uniform(program, "tex"),
        alpha: uniform(program, "alpha"),
        round_frame: uniform(program, "round_frame"),
        round_half: uniform(program, "round_half"),
        radius: uniform(program, "radius"),
        tone: uniform(program, "tone"),
        pos: attrib(program, "pos"),
    })
}

unsafe fn batch_program(frag: &str) -> Result<BatchProgram, String> {
    let program = link(BATCH_VERT, &format!("{PRECISION}{frag}"))?;
    Ok(BatchProgram {
        program,
        proj: uniform(program, "proj"),
        tex: uniform(program, "tex"),
        pos: attrib(program, "pos"),
        uv: attrib(program, "uv"),
        color: attrib(program, "color"),
    })
}

/// Whether fragment shaders have highp floats, which kine's noise needs.
unsafe fn fragment_highp() -> bool {
    let (mut range, mut precision) = ([0; 2], 0);
    glGetShaderPrecisionFormat(
        FRAGMENT_SHADER,
        HIGH_FLOAT,
        range.as_mut_ptr(),
        &mut precision,
    );
    precision > 0
}

/// The ember program, on a GPU that can run it.
unsafe fn ember_program() -> Option<EmberProgram> {
    if !fragment_highp() {
        eprintln!(
            "0xin: this GPU has no highp floats in fragment shaders; \
             windows that would burn away (style \"ember\") fade instead"
        );
        return None;
    }
    use kine::shaders::gles2::{EMBER_DISSOLVE, EMBER_RAMP, SIMPLEX2D};
    let frag =
        format!("precision highp float;\n{SIMPLEX2D}{EMBER_DISSOLVE}{EMBER_RAMP}{EMBER_FRAG}");
    match link(COMMON_VERT, &frag) {
        Ok(program) => Some(EmberProgram {
            program,
            proj: uniform(program, "proj"),
            tex_proj: uniform(program, "tex_proj"),
            tex: uniform(program, "tex"),
            alpha: uniform(program, "alpha"),
            burn: uniform(program, "burn"),
            drift: uniform(program, "drift"),
            pos: attrib(program, "pos"),
        }),
        Err(e) => {
            eprintln!("0xin: no ember program, windows fade instead: {e}");
            None
        }
    }
}

/// Upload the rain's glyphs (kine's `atlas`), once.
unsafe fn glyph_atlas() -> GLuint {
    let (w, h, pixels) = kine::effects::rain::atlas();
    let mut atlas = 0;
    glGenTextures(1, &mut atlas);
    glBindTexture(TEXTURE_2D, atlas);
    // Pixels drawn bigger stay square pixels.
    glTexParameteri(TEXTURE_2D, TEXTURE_MIN_FILTER, NEAREST);
    glTexParameteri(TEXTURE_2D, TEXTURE_MAG_FILTER, NEAREST);
    glTexParameteri(TEXTURE_2D, TEXTURE_WRAP_S, CLAMP_TO_EDGE);
    glTexParameteri(TEXTURE_2D, TEXTURE_WRAP_T, CLAMP_TO_EDGE);
    glTexImage2D(
        TEXTURE_2D,
        0,
        RGBA as GLint,
        w,
        h,
        0,
        RGBA,
        UNSIGNED_BYTE,
        pixels.as_ptr() as *const c_void,
    );
    glBindTexture(TEXTURE_2D, 0);
    atlas
}

impl Programs {
    /// Compile everything. Needs the renderer's EGL context current, which
    /// it is inside a render pass.
    pub(crate) unsafe fn new() -> Result<Programs, String> {
        let quad = link(COMMON_VERT, &format!("{PRECISION}{QUAD_FRAG}"))?;
        let quad = QuadProgram {
            program: quad,
            proj: uniform(quad, "proj"),
            color: uniform(quad, "color"),
            pos: attrib(quad, "pos"),
        };
        let rgba = tex_program("", "sampler2D", "texture2D(tex, v_texcoord)")?;
        let rgbx = tex_program("", "sampler2D", "vec4(texture2D(tex, v_texcoord).rgb, 1.0)")?;
        let external = tex_program(
            "#extension GL_OES_EGL_image_external : require\n",
            "samplerExternalOES",
            "texture2D(tex, v_texcoord)",
        )
        .ok();
        Ok(Programs {
            quad,
            rgba,
            rgbx,
            external,
            glyphs: batch_program(GLYPH_FRAG)?,
            atlas: glyph_atlas(),
            pieces: batch_program(PIECES_FRAG)?,
            ember: ember_program(),
        })
    }
}

/// Draw the unit square stretched over `dst`, once per clip rectangle — only
/// that part of it — the way wlroots' pass clips (`render()` in
/// `render/gles2/pass.c`), so no scissor state is involved.
unsafe fn draw_clipped(pos: GLuint, dst: &super::geom::Rect, clips: &[super::geom::Rect]) {
    let (w, h) = (dst.w as f32, dst.h as f32);
    let mut verts: Vec<f32> = Vec::with_capacity(clips.len() * 12);
    for c in clips {
        let x1 = (c.x - dst.x) as f32 / w;
        let y1 = (c.y - dst.y) as f32 / h;
        let x2 = (c.x + c.w - dst.x) as f32 / w;
        let y2 = (c.y + c.h - dst.y) as f32 / h;
        verts.extend_from_slice(&[x1, y1, x2, y1, x1, y2, x2, y1, x2, y2, x1, y2]);
    }
    if verts.is_empty() {
        return;
    }
    glEnableVertexAttribArray(pos);
    glVertexAttribPointer(pos, 2, FLOAT, 0, 0, verts.as_ptr() as *const c_void);
    glDrawArrays(TRIANGLES, 0, (verts.len() / 2) as i32);
    glDisableVertexAttribArray(pos);
}

fn set_blend(on: bool) {
    unsafe {
        if on {
            glEnable(BLEND);
        } else {
            glDisable(BLEND);
        }
    }
}

/// A solid rectangle, `color` premultiplied.
pub(crate) unsafe fn draw_rect(
    programs: &Programs,
    proj: &super::geom::Mat3,
    dst: &super::geom::Rect,
    color: [f32; 4],
    clips: &[super::geom::Rect],
) {
    let p = &programs.quad;
    set_blend(color[3] != 1.0);
    glUseProgram(p.program);
    glUniformMatrix3fv(p.proj, 1, 0, super::geom::box_matrix(proj, dst).as_ptr());
    glUniform4f(p.color, color[0], color[1], color[2], color[3]);
    draw_clipped(p.pos, dst, clips);
}

/// A texture to draw: its GL name and target, whether its alpha counts, and
/// its size in pixels.
#[derive(Clone, Copy)]
pub(crate) struct GlTexture {
    pub id: GLuint,
    pub target: GLenum,
    pub has_alpha: bool,
    pub width: u32,
    pub height: u32,
}

/// A window's rounded box, in buffer pixels, and its corner radius.
#[derive(Clone, Copy)]
pub(crate) struct Rounding {
    pub rect: super::geom::Rect,
    pub radius: f32,
}

/// A window's colours changed as it switches off or on like a tube
/// (`TEX_FRAG`'s `tone`): its brightness, how much every other line of
/// `line` buffer pixels is darkened, whether those run along the buffer's
/// rows (`upright`) or down them, and the window's box (buffer pixels),
/// whose centre the lines are counted from.
#[derive(Clone, Copy)]
pub(crate) struct Tone {
    pub bright: f32,
    pub scanlines: f32,
    pub line: f32,
    pub upright: bool,
    pub rect: super::geom::Rect,
}

/// How a texture is drawn: the part of it (`src`, texture pixels), where to
/// (`dst`, buffer pixels), turned by `transform`, at `alpha`, `nearest`
/// sampling or bilinear, cut to `round` if it belongs to a rounded window,
/// its colours changed by `tone`.
pub(crate) struct TextureDraw {
    pub tex: GlTexture,
    pub src: (f64, f64, f64, f64),
    pub dst: super::geom::Rect,
    pub transform: super::geom::Transform,
    pub alpha: f32,
    pub nearest: bool,
    pub round: Option<Rounding>,
    pub tone: Option<Tone>,
}

/// Draw a texture; false when it needs a program this driver lacks.
pub(crate) unsafe fn draw_texture(
    programs: &Programs,
    proj: &super::geom::Mat3,
    draw: &TextureDraw,
    clips: &[super::geom::Rect],
) -> bool {
    let tex = &draw.tex;
    let p = match tex.target {
        TEXTURE_EXTERNAL_OES => match &programs.external {
            Some(p) => p,
            None => return false,
        },
        _ if tex.has_alpha => &programs.rgba,
        _ => &programs.rgbx,
    };
    // An opaque texture at full alpha covers what is under it outright —
    // unless its corners are cut.
    set_blend(tex.has_alpha || draw.alpha != 1.0 || draw.round.is_some());
    glUseProgram(p.program);
    glActiveTexture(TEXTURE0);
    glBindTexture(tex.target, tex.id);
    let filter = if draw.nearest { NEAREST } else { LINEAR };
    glTexParameteri(tex.target, TEXTURE_MIN_FILTER, filter);
    glTexParameteri(tex.target, TEXTURE_MAG_FILTER, filter);
    glUniform1i(p.tex, 0);
    glUniform1f(p.alpha, draw.alpha);
    glUniformMatrix3fv(
        p.proj,
        1,
        0,
        super::geom::box_matrix(proj, &draw.dst).as_ptr(),
    );
    let (sx, sy, sw, sh) = draw.src;
    let (tw, th) = (f64::from(tex.width), f64::from(tex.height));
    let normalised = (
        (sx / tw) as f32,
        (sy / th) as f32,
        (sw / tw) as f32,
        (sh / th) as f32,
    );
    let tex_m = super::geom::tex_matrix(normalised, draw.transform);
    glUniformMatrix3fv(p.tex_proj, 1, 0, tex_m.as_ptr());
    // Where each pixel is from the centre of the window's box, for the
    // corners and the scanlines (the same box when both are there).
    let frame = draw.round.map(|r| r.rect).or(draw.tone.map(|t| t.rect));
    if let Some(b) = frame {
        let (cx, cy) = (b.x as f32 + b.w as f32 / 2.0, b.y as f32 + b.h as f32 / 2.0);
        let d = &draw.dst;
        glUniform4f(
            p.round_frame,
            d.x as f32 - cx,
            d.y as f32 - cy,
            d.w as f32,
            d.h as f32,
        );
    }
    match draw.round {
        Some(round) => {
            glUniform2f(
                p.round_half,
                round.rect.w as f32 / 2.0,
                round.rect.h as f32 / 2.0,
            );
            glUniform1f(p.radius, round.radius);
        }
        None => glUniform1f(p.radius, 0.0),
    }
    match draw.tone {
        Some(t) => glUniform4f(
            p.tone,
            t.bright,
            t.scanlines,
            t.line,
            if t.upright { 1.0 } else { 0.0 },
        ),
        None => glUniform4f(p.tone, 1.0, 0.0, 1.0, 1.0),
    }
    draw_clipped(p.pos, &draw.dst, clips);
    glBindTexture(tex.target, 0);
    true
}

/// One quad of a batch (`draw_batch`): where (buffer pixels), which part of
/// the texture (normalised x, y, width, height), in what colour
/// (premultiplied). A glyph or tint of the rain, or a piece of a window.
pub(crate) struct GlyphQuad {
    pub dst: super::geom::Rect,
    pub src: (f32, f32, f32, f32),
    pub color: [f32; 4],
}

/// Draw the rain's (or a dissolve's) glyphs and tints in one go, each cut to
/// `clips`, turned by the output's `transform` as a texture would be.
pub(crate) unsafe fn draw_glyphs(
    programs: &Programs,
    proj: &super::geom::Mat3,
    quads: &[GlyphQuad],
    transform: super::geom::Transform,
    clips: &[super::geom::Rect],
) {
    draw_batch(
        &programs.glyphs,
        programs.atlas,
        proj,
        quads,
        transform,
        clips,
    );
}

/// Draw `quads` from texture `tex` with batch program `p`, in one go, each
/// cut to `clips`, turned by the output's `transform` as a texture would be.
pub(crate) unsafe fn draw_batch(
    p: &BatchProgram,
    tex: GLuint,
    proj: &super::geom::Mat3,
    quads: &[GlyphQuad],
    transform: super::geom::Transform,
    clips: &[super::geom::Rect],
) {
    // x, y, u, v, r, g, b, a per vertex; six vertices a quad.
    const FLOATS: usize = 8;
    let mut verts: Vec<f32> = Vec::with_capacity(quads.len() * 6 * FLOATS);
    for q in quads {
        let d = &q.dst;
        if d.w <= 0 || d.h <= 0 {
            continue;
        }
        let tm = super::geom::tex_matrix(q.src, transform);
        for c in clips {
            let Some(r) = d.intersect(c) else {
                continue;
            };
            let corner = |x: i32, y: i32| {
                let u = (x - d.x) as f32 / d.w as f32;
                let v = (y - d.y) as f32 / d.h as f32;
                [
                    x as f32,
                    y as f32,
                    tm[0] * u + tm[1] * v + tm[2],
                    tm[3] * u + tm[4] * v + tm[5],
                    q.color[0],
                    q.color[1],
                    q.color[2],
                    q.color[3],
                ]
            };
            let (x1, y1, x2, y2) = (r.x, r.y, r.x + r.w, r.y + r.h);
            for (x, y) in [(x1, y1), (x2, y1), (x1, y2), (x2, y1), (x2, y2), (x1, y2)] {
                verts.extend_from_slice(&corner(x, y));
            }
        }
    }
    if verts.is_empty() {
        return;
    }
    set_blend(true);
    glUseProgram(p.program);
    glActiveTexture(TEXTURE0);
    glBindTexture(TEXTURE_2D, tex);
    glUniform1i(p.tex, 0);
    glUniformMatrix3fv(p.proj, 1, 0, proj.as_ptr());
    let stride = (FLOATS * std::mem::size_of::<f32>()) as i32;
    let base = verts.as_ptr();
    for (attr, size, offset) in [(p.pos, 2, 0), (p.uv, 2, 2), (p.color, 4, 4)] {
        glEnableVertexAttribArray(attr);
        glVertexAttribPointer(
            attr,
            size,
            FLOAT,
            0,
            stride,
            base.add(offset) as *const c_void,
        );
    }
    glDrawArrays(TRIANGLES, 0, (verts.len() / FLOATS) as i32);
    for attr in [p.pos, p.uv, p.color] {
        glDisableVertexAttribArray(attr);
    }
    glBindTexture(TEXTURE_2D, 0);
}

/// Draw a window burning away (`EMBER_FRAG`) from `tex`, the texture it was
/// drawn into, onto `dst`, turned by the output's `transform`; cut to
/// `clips`. `burn` and `drift` as the shader has them.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn draw_ember(
    p: &EmberProgram,
    proj: &super::geom::Mat3,
    tex: GLuint,
    dst: &super::geom::Rect,
    transform: super::geom::Transform,
    burn: [f32; 4],
    drift: [f32; 3],
    clips: &[super::geom::Rect],
) {
    set_blend(true);
    glUseProgram(p.program);
    glActiveTexture(TEXTURE0);
    glBindTexture(TEXTURE_2D, tex);
    glUniform1i(p.tex, 0);
    glUniform1f(p.alpha, 1.0);
    glUniform4f(p.burn, burn[0], burn[1], burn[2], burn[3]);
    glUniform3f(p.drift, drift[0], drift[1], drift[2]);
    glUniformMatrix3fv(p.proj, 1, 0, super::geom::box_matrix(proj, dst).as_ptr());
    let tex_m = super::geom::tex_matrix((0.0, 0.0, 1.0, 1.0), transform);
    glUniformMatrix3fv(p.tex_proj, 1, 0, tex_m.as_ptr());
    draw_clipped(p.pos, dst, clips);
    glBindTexture(TEXTURE_2D, 0);
}

/// A texture a window is drawn into before an effect draws it onto the
/// output, and the framebuffer that draws into it.
struct Target {
    framebuffer: GLuint,
    tex: GLuint,
    size: (i32, i32),
    used: bool,
}

impl Target {
    /// A `w` × `h` texture to draw into; None if this driver can't draw
    /// into one. Leaves its framebuffer bound.
    unsafe fn new(w: i32, h: i32) -> Option<Target> {
        let mut tex = 0;
        glGenTextures(1, &mut tex);
        glBindTexture(TEXTURE_2D, tex);
        glTexParameteri(TEXTURE_2D, TEXTURE_MIN_FILTER, LINEAR);
        glTexParameteri(TEXTURE_2D, TEXTURE_MAG_FILTER, LINEAR);
        glTexParameteri(TEXTURE_2D, TEXTURE_WRAP_S, CLAMP_TO_EDGE);
        glTexParameteri(TEXTURE_2D, TEXTURE_WRAP_T, CLAMP_TO_EDGE);
        glTexImage2D(
            TEXTURE_2D,
            0,
            RGBA as GLint,
            w,
            h,
            0,
            RGBA,
            UNSIGNED_BYTE,
            std::ptr::null(),
        );
        glBindTexture(TEXTURE_2D, 0);
        let mut framebuffer = 0;
        glGenFramebuffers(1, &mut framebuffer);
        glBindFramebuffer(FRAMEBUFFER, framebuffer);
        glFramebufferTexture2D(FRAMEBUFFER, COLOR_ATTACHMENT0, TEXTURE_2D, tex, 0);
        let target = Target {
            framebuffer,
            tex,
            size: (w, h),
            used: false,
        };
        if glCheckFramebufferStatus(FRAMEBUFFER) != FRAMEBUFFER_COMPLETE {
            target.delete();
            return None;
        }
        Some(target)
    }

    unsafe fn delete(&self) {
        glDeleteFramebuffers(1, &self.framebuffer);
        glDeleteTextures(1, &self.tex);
    }
}

/// The textures windows are drawn into before an effect draws them onto
/// an output (`render::frame`'s captures), by window and output: kept from
/// frame to frame while the window animates, and dropped once a frame of
/// that output no longer needs one.
#[derive(Default)]
pub(crate) struct Captures(HashMap<(usize, usize), Target>);

impl Captures {
    /// Draw into the texture for `key` (window, output), `w` × `h` pixels,
    /// cleared, until `end`. The texture, and the framebuffer `end` goes
    /// back to; None if no texture can be drawn into.
    pub(crate) unsafe fn begin(
        &mut self,
        key: (usize, usize),
        w: i32,
        h: i32,
    ) -> Option<(GLuint, GLint)> {
        let mut back = 0;
        glGetIntegerv(FRAMEBUFFER_BINDING, &mut back);
        if self.0.get(&key).is_some_and(|t| t.size != (w, h)) {
            if let Some(old) = self.0.remove(&key) {
                old.delete();
            }
        }
        let t = match self.0.entry(key) {
            Entry::Occupied(e) => e.into_mut(),
            Entry::Vacant(e) => match Target::new(w, h) {
                Some(t) => e.insert(t),
                None => {
                    glBindFramebuffer(FRAMEBUFFER, back as GLuint);
                    return None;
                }
            },
        };
        t.used = true;
        glBindFramebuffer(FRAMEBUFFER, t.framebuffer);
        glViewport(0, 0, w, h);
        glDisable(SCISSOR_TEST);
        glClearColor(0.0, 0.0, 0.0, 0.0);
        glClear(COLOR_BUFFER_BIT);
        Some((t.tex, back))
    }

    /// Back to drawing into framebuffer `back`, `w` × `h` (the output's).
    pub(crate) unsafe fn end(back: GLint, w: i32, h: i32) {
        glBindFramebuffer(FRAMEBUFFER, back as GLuint);
        glViewport(0, 0, w, h);
    }

    /// A frame of `output` is drawn: drop its textures it didn't use.
    pub(crate) unsafe fn sweep(&mut self, output: usize) {
        self.0.retain(|&(_, out), t| {
            if out != output {
                return true;
            }
            let keep = std::mem::take(&mut t.used);
            if !keep {
                t.delete();
            }
            keep
        });
    }
}
