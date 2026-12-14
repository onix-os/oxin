//! Geometry for the renderer: rectangles, the eight output transforms, the
//! 3×3 matrices the shaders take, and a small region type for damage and
//! occlusion. Ported from wlroots (`util/box.c`, `util/transform.c`,
//! `util/matrix.c`, `types/scene/wlr_scene.c`) so frames come out pixel for
//! pixel as wlroots' scene renderer draws them; pure, so it is unit-tested.

/// An integer rectangle: x, y, width, height.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Rect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

impl Rect {
    pub(crate) const fn new(x: i32, y: i32, w: i32, h: i32) -> Self {
        Rect { x, y, w, h }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.w <= 0 || self.h <= 0
    }

    pub(crate) fn intersect(&self, other: &Rect) -> Option<Rect> {
        let x1 = self.x.max(other.x);
        let y1 = self.y.max(other.y);
        let x2 = (self.x + self.w).min(other.x + other.w);
        let y2 = (self.y + self.h).min(other.y + other.h);
        (x2 > x1 && y2 > y1).then(|| Rect::new(x1, y1, x2 - x1, y2 - y1))
    }

    /// What is left of `self` once `cut` is taken away: up to four pieces
    /// (above, below, left, right of the overlap), none overlapping.
    fn subtract(&self, cut: &Rect, out: &mut Vec<Rect>) {
        let Some(i) = self.intersect(cut) else {
            out.push(*self);
            return;
        };
        let (right, bottom) = (self.x + self.w, self.y + self.h);
        let (i_right, i_bottom) = (i.x + i.w, i.y + i.h);
        if i.y > self.y {
            out.push(Rect::new(self.x, self.y, self.w, i.y - self.y));
        }
        if i_bottom < bottom {
            out.push(Rect::new(self.x, i_bottom, self.w, bottom - i_bottom));
        }
        if i.x > self.x {
            out.push(Rect::new(self.x, i.y, i.x - self.x, i.h));
        }
        if i_right < right {
            out.push(Rect::new(i_right, i.y, right - i_right, i.h));
        }
    }
}

/// A set of non-overlapping rectangles. Damage arrives this way, and
/// occlusion only ever intersects and subtracts, which keep it that way.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Region(pub Vec<Rect>);

impl Region {
    pub(crate) fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub(crate) fn intersect_rect(&self, r: &Rect) -> Region {
        Region(self.0.iter().filter_map(|a| a.intersect(r)).collect())
    }

    /// What lies in both. Pieces of two sets that don't overlap don't
    /// overlap either.
    pub(crate) fn intersect_region(&self, other: &Region) -> Region {
        Region(
            self.0
                .iter()
                .flat_map(|a| other.0.iter().filter_map(|b| a.intersect(b)))
                .collect(),
        )
    }

    pub(crate) fn subtract_rect(&mut self, cut: &Rect) {
        if cut.is_empty() {
            return;
        }
        let mut out = Vec::with_capacity(self.0.len());
        for r in &self.0 {
            r.subtract(cut, &mut out);
        }
        self.0 = out;
    }
}

/// A `wl_output_transform`: bit 0 = rotate 90°, bit 1 = rotate 180°, bit 2 =
/// flip. Values 0–7, as in the protocol.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Transform(pub u32);

impl Transform {
    #[cfg(test)]
    pub(crate) const NORMAL: Transform = Transform(0);
    pub(crate) const FLIPPED_180: Transform = Transform(6);
    const ROT_90: u32 = 1;
    const ROT_180: u32 = 2;
    const FLIPPED: u32 = 4;

    pub(crate) fn swaps_axes(self) -> bool {
        self.0 & Self::ROT_90 != 0
    }

    /// `wlr_output_transform_invert`.
    pub(crate) fn invert(self) -> Transform {
        if self.0 & Self::ROT_90 != 0 && self.0 & Self::FLIPPED == 0 {
            Transform(self.0 ^ Self::ROT_180)
        } else {
            self
        }
    }

    /// `wlr_output_transform_compose`: `self` first, then `then`.
    pub(crate) fn compose(self, then: Transform) -> Transform {
        let flipped = (self.0 ^ then.0) & Self::FLIPPED;
        let mask = Self::ROT_90 | Self::ROT_180;
        let rotated = if then.0 & Self::FLIPPED != 0 {
            then.0.wrapping_sub(self.0) & mask
        } else {
            (self.0 + then.0) & mask
        };
        Transform(flipped | rotated)
    }
}

/// `wlr_box_transform`: `r` in a `width` × `height` space, as it lands once
/// that space is transformed.
pub(crate) fn box_transform(r: &Rect, t: Transform, width: i32, height: i32) -> Rect {
    let (w, h) = if t.swaps_axes() {
        (r.h, r.w)
    } else {
        (r.w, r.h)
    };
    let (x, y) = match t.0 {
        0 => (r.x, r.y),
        1 => (height - r.y - r.h, r.x),
        2 => (width - r.x - r.w, height - r.y - r.h),
        3 => (r.y, width - r.x - r.w),
        4 => (width - r.x - r.w, r.y),
        5 => (r.y, r.x),
        6 => (r.x, height - r.y - r.h),
        _ => (height - r.y - r.h, width - r.x - r.w),
    };
    Rect::new(x, y, w, h)
}

/// The scene's `scale_box`: both edges rounded, so boxes that touch in
/// logical pixels still touch once scaled.
pub(crate) fn scale_box(r: &Rect, scale: f32) -> Rect {
    let s = f64::from(scale);
    let edge = |v: i32| (f64::from(v) * s).round() as i32;
    Rect::new(
        edge(r.x),
        edge(r.y),
        edge(r.x + r.w) - edge(r.x),
        edge(r.y + r.h) - edge(r.y),
    )
}

/// Like `scale_box`, but only ever shrinking: for opaque areas, where
/// claiming a pixel that is only partly covered would hide what shows
/// through it.
pub(crate) fn scale_box_inner(r: &Rect, scale: f32) -> Rect {
    let s = f64::from(scale);
    let (x1, y1) = ((f64::from(r.x) * s).ceil(), (f64::from(r.y) * s).ceil());
    let x2 = (f64::from(r.x + r.w) * s).floor();
    let y2 = (f64::from(r.y + r.h) * s).floor();
    Rect::new(x1 as i32, y1 as i32, (x2 - x1) as i32, (y2 - y1) as i32)
}

/// A row-major 3×3 matrix, as `util/matrix.c` keeps them.
pub(crate) type Mat3 = [f32; 9];

const IDENTITY: Mat3 = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];

const TRANSFORMS: [Mat3; 8] = [
    [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
    [-1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0],
    [0.0, -1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
    [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
    [0.0, 1.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
    [1.0, 0.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 1.0],
    [0.0, -1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0],
];

fn multiply(a: &Mat3, b: &Mat3) -> Mat3 {
    let mut p = [0.0; 9];
    for row in 0..3 {
        for col in 0..3 {
            p[row * 3 + col] =
                a[row * 3] * b[col] + a[row * 3 + 1] * b[3 + col] + a[row * 3 + 2] * b[6 + col];
        }
    }
    p
}

fn translate(m: &Mat3, x: f32, y: f32) -> Mat3 {
    multiply(m, &[1.0, 0.0, x, 0.0, 1.0, y, 0.0, 0.0, 1.0])
}

fn scale(m: &Mat3, x: f32, y: f32) -> Mat3 {
    multiply(m, &[x, 0.0, 0.0, 0.0, y, 0.0, 0.0, 0.0, 1.0])
}

fn transform(m: &Mat3, t: Transform) -> Mat3 {
    multiply(m, &TRANSFORMS[t.0 as usize & 7])
}

/// `matrix_projection`: buffer pixels to clip space. The GLES2 render pass
/// uses it with `FLIPPED_180`, so row 0 of the buffer is the top.
pub(crate) fn projection(width: i32, height: i32, t: Transform) -> Mat3 {
    let tm = &TRANSFORMS[t.0 as usize & 7];
    let (x, y) = (2.0 / width as f32, 2.0 / height as f32);
    let mut m = [0.0; 9];
    m[0] = x * tm[0];
    m[1] = x * tm[1];
    m[3] = y * -tm[3];
    m[4] = y * -tm[4];
    m[2] = -(1.0f32).copysign(m[0] + m[1]);
    m[5] = -(1.0f32).copysign(m[3] + m[4]);
    m[8] = 1.0;
    m
}

/// The pass's `set_proj_matrix`: the unit square onto `dst`, then the
/// projection.
pub(crate) fn box_matrix(proj: &Mat3, dst: &Rect) -> Mat3 {
    let m = scale(
        &translate(&IDENTITY, dst.x as f32, dst.y as f32),
        dst.w as f32,
        dst.h as f32,
    );
    multiply(proj, &m)
}

/// The pass's `set_tex_matrix`: unit-square positions to texture
/// coordinates for the normalised source box `(x, y, w, h)`.
pub(crate) fn tex_matrix(src: (f32, f32, f32, f32), t: Transform) -> Mat3 {
    let m = translate(&IDENTITY, src.0, src.1);
    let m = scale(&m, src.2, src.3);
    let m = translate(&m, 0.5, 0.5);
    // Textures have their origin elsewhere, so a rotation goes the other way.
    let m = if t.swaps_axes() {
        transform(&m, t.invert())
    } else {
        transform(&m, t)
    };
    translate(&m, -0.5, -0.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_two_regions_share() {
        let a = Region(vec![Rect::new(0, 0, 10, 10), Rect::new(10, 0, 10, 10)]);
        let b = Region(vec![Rect::new(5, 5, 10, 10)]);
        assert_eq!(
            a.intersect_region(&b),
            Region(vec![Rect::new(5, 5, 5, 5), Rect::new(10, 5, 5, 5)])
        );
        assert!(a.intersect_region(&Region::default()).is_empty());
    }

    #[test]
    fn invert_and_compose_match_wlroots() {
        // Only the plain 90° and 270° rotations differ from their inverse.
        let inverse = [0, 3, 2, 1, 4, 5, 6, 7];
        for (t, want) in inverse.iter().enumerate() {
            assert_eq!(Transform(t as u32).invert(), Transform(*want), "invert {t}");
        }
        for t in 0..8 {
            let t = Transform(t);
            assert_eq!(
                t.compose(t.invert()),
                Transform::NORMAL,
                "{t:?} then its inverse"
            );
            assert_eq!(Transform::NORMAL.compose(t), t);
        }
        // 90° twice is 180°; a flip then 90° is FLIPPED_270 in wlroots' terms.
        assert_eq!(Transform(1).compose(Transform(1)), Transform(2));
        assert_eq!(Transform(1).compose(Transform(4)), Transform(4 | 3));
    }

    #[test]
    fn box_transform_rotates_a_box_in_its_space() {
        let r = Rect::new(10, 20, 30, 40);
        // In a 100 × 200 space.
        assert_eq!(box_transform(&r, Transform(0), 100, 200), r);
        assert_eq!(
            box_transform(&r, Transform(1), 100, 200),
            Rect::new(140, 10, 40, 30)
        );
        assert_eq!(
            box_transform(&r, Transform(2), 100, 200),
            Rect::new(60, 140, 30, 40)
        );
        assert_eq!(
            box_transform(&r, Transform(3), 100, 200),
            Rect::new(20, 60, 40, 30)
        );
        assert_eq!(
            box_transform(&r, Transform(6), 100, 200),
            Rect::new(10, 140, 30, 40)
        );
    }

    #[test]
    fn scaled_boxes_that_touch_still_touch() {
        let (a, b) = (Rect::new(0, 0, 3, 3), Rect::new(3, 0, 3, 3));
        let (sa, sb) = (scale_box(&a, 1.5), scale_box(&b, 1.5));
        assert_eq!(sa.x + sa.w, sb.x);
        assert_eq!(
            scale_box(&Rect::new(1, 1, 3, 3), 1.5),
            Rect::new(2, 2, 4, 4)
        );
        // The inner scaling never claims a partly covered pixel.
        assert_eq!(
            scale_box_inner(&Rect::new(1, 1, 3, 3), 1.5),
            Rect::new(2, 2, 4, 4)
        );
        assert_eq!(
            scale_box_inner(&Rect::new(1, 0, 2, 1), 1.5),
            Rect::new(2, 0, 2, 1)
        );
    }

    #[test]
    fn subtracting_leaves_disjoint_pieces_covering_the_rest() {
        let mut region = Region(vec![Rect::new(0, 0, 10, 10)]);
        region.subtract_rect(&Rect::new(3, 3, 4, 4));
        let area: i32 = region.0.iter().map(|r| r.w * r.h).sum();
        assert_eq!(area, 100 - 16);
        for (i, a) in region.0.iter().enumerate() {
            for b in &region.0[i + 1..] {
                assert!(a.intersect(b).is_none(), "{a:?} overlaps {b:?}");
            }
            assert!(a.intersect(&Rect::new(3, 3, 4, 4)).is_none());
        }
        region.subtract_rect(&Rect::new(-5, -5, 50, 50));
        assert!(region.is_empty());
    }

    // The projection maps the buffer's corners onto clip space, top row up.
    #[test]
    fn projection_and_box_matrix_put_a_box_where_wlroots_does() {
        let proj = projection(200, 100, Transform::FLIPPED_180);
        let m = box_matrix(&proj, &Rect::new(50, 25, 100, 50));
        // The shader computes `vec3(pos, 1) * proj` with the matrix uploaded
        // untransposed, i.e. row-major m applied as m · pos.
        let apply = |x: f32, y: f32| (m[0] * x + m[1] * y + m[2], m[3] * x + m[4] * y + m[5]);
        assert_eq!(apply(0.0, 0.0), (-0.5, -0.5));
        assert_eq!(apply(1.0, 1.0), (0.5, 0.5));
        assert_eq!(projection(200, 100, Transform::FLIPPED_180)[4], 0.02);
    }

    #[test]
    fn tex_matrix_is_identity_for_a_whole_upright_texture() {
        let m = tex_matrix((0.0, 0.0, 1.0, 1.0), Transform::NORMAL);
        for (a, b) in m.iter().zip(IDENTITY.iter()) {
            assert!((a - b).abs() < 1e-6, "{m:?}");
        }
    }
}
