//! Where a clip's picture lands in the frame, said once.
//!
//! Four things have to agree about this: the render graph, the native preview, the
//! viewer's handles in the window, and the interchange files. They used to say it four
//! times, each with a comment naming the others, and nothing held them together. The
//! convention lives here now, as one object built from a clip's transform:
//!
//! - the picture is first fitted to the frame, as large as fits, centred;
//! - scale and rotation turn about the anchor;
//! - the anchor is then put where the position says, measured from the frame's centre;
//! - y counts downwards, so a positive rotation is clockwise.
//!
//! That is Premiere's convention, which is what makes a cut sent there look the same.
//!
//! The arithmetic is in floats because it is geometry rather than document: the
//! transform it reads is exact, and this is the boundary where it stops being.

use crate::model::Transform;

/// A point in frame pixels: x to the right, y downwards, from the frame's top left.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Point {
    pub x: f64,
    pub y: f64,
}

/// A size in frame pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Size {
    pub width: f64,
    pub height: f64,
}

impl Size {
    pub fn of(width: u32, height: u32) -> Self {
        Self {
            width: f64::from(width),
            height: f64::from(height),
        }
    }

    pub fn centre(self) -> Point {
        Point {
            x: self.width / 2.0,
            y: self.height / 2.0,
        }
    }
}

/// An affine map of the frame, in the layout every graphics API here uses:
/// `x' = a·x + c·y + tx` and `y' = b·x + d·y + ty`.
///
/// Named the way Core Graphics names it, because that is the one consumer that takes
/// the six numbers as they are, and a second naming would mean translating at the one
/// place a mistake would be invisible.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Affine {
    pub a: f64,
    pub b: f64,
    pub c: f64,
    pub d: f64,
    pub tx: f64,
    pub ty: f64,
}

impl Affine {
    pub const IDENTITY: Self = Self {
        a: 1.0,
        b: 0.0,
        c: 0.0,
        d: 1.0,
        tx: 0.0,
        ty: 0.0,
    };

    pub fn translation(tx: f64, ty: f64) -> Self {
        Self {
            tx,
            ty,
            ..Self::IDENTITY
        }
    }

    pub fn scaling(sx: f64, sy: f64) -> Self {
        Self {
            a: sx,
            d: sy,
            ..Self::IDENTITY
        }
    }

    /// Clockwise, because y counts downwards.
    pub fn rotation(radians: f64) -> Self {
        let (sin, cos) = radians.sin_cos();
        Self {
            a: cos,
            b: sin,
            c: -sin,
            d: cos,
            tx: 0.0,
            ty: 0.0,
        }
    }

    /// This map, then `next`.
    pub fn then(self, next: Self) -> Self {
        Self {
            a: next.a * self.a + next.c * self.b,
            b: next.b * self.a + next.d * self.b,
            c: next.a * self.c + next.c * self.d,
            d: next.b * self.c + next.d * self.d,
            tx: next.a * self.tx + next.c * self.ty + next.tx,
            ty: next.b * self.tx + next.d * self.ty + next.ty,
        }
    }

    pub fn apply(self, p: Point) -> Point {
        Point {
            x: self.a * p.x + self.c * p.y + self.tx,
            y: self.b * p.x + self.d * p.y + self.ty,
        }
    }
}

/// The picture fitted to the frame before any transform: as large as fits, centred.
///
/// Where the fit lands is the one part a renderer may leave to its own scaler, because
/// the real size of a sideways clip is only known once the file is decoded. It is here
/// for everything that has to draw the picture rather than describe it.
pub fn fitted(source: Size, canvas: Size) -> (Point, Size) {
    if source.width <= 0.0 || source.height <= 0.0 {
        return (
            canvas.centre(),
            Size {
                width: 0.0,
                height: 0.0,
            },
        );
    }
    let factor = (canvas.width / source.width).min(canvas.height / source.height);
    let size = Size {
        width: source.width * factor,
        height: source.height * factor,
    };
    let at = Point {
        x: (canvas.width - size.width) / 2.0,
        y: (canvas.height - size.height) / 2.0,
    };
    (at, size)
}

/// Where one clip's picture lands in one frame.
///
/// Built from the transform and the frame; everything a consumer needs is asked of it
/// rather than worked out again. A consumer that wants the six numbers takes
/// [`Placement::map`], one that wants a corner asks [`Placement::point`], and one that
/// composites a picture already fitted and scaled for it asks
/// [`Placement::centre_offset`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Placement {
    map: Affine,
    canvas: Size,
}

impl Placement {
    pub fn of(transform: Transform, canvas: Size) -> Self {
        let centre = canvas.centre();
        let (ax, ay) = transform.anchor_px();
        let (px, py) = transform.position_px();
        let (sx, sy) = transform.scale_factor();
        let map = Affine::translation(-(centre.x + ax), -(centre.y + ay))
            .then(Affine::scaling(sx, sy))
            .then(Affine::rotation(transform.rotation_radians()))
            .then(Affine::translation(centre.x + px, centre.y + py));
        Self { map, canvas }
    }

    /// The six numbers, for a consumer that applies them itself.
    pub fn map(self) -> Affine {
        self.map
    }

    /// Where a point of the frame ends up.
    pub fn point(self, p: Point) -> Point {
        self.map.apply(p)
    }

    /// How far the picture's centre moves from the frame's, in frame pixels.
    ///
    /// What an overlay needs: a compositor that has already scaled and turned the
    /// picture only has to be told where to put it. It is the centre of the frame put
    /// through the map, because the fit leaves the picture centred there.
    pub fn centre_offset(self) -> (f64, f64) {
        let centre = self.canvas.centre();
        let moved = self.point(centre);
        (moved.x - centre.x, moved.y - centre.y)
    }

    /// The picture's four corners after the transform, clockwise from the top left.
    pub fn quad(self, source: Size) -> [Point; 4] {
        let (at, size) = fitted(source, self.canvas);
        let (right, bottom) = (at.x + size.width, at.y + size.height);
        [
            self.point(at),
            self.point(Point { x: right, y: at.y }),
            self.point(Point {
                x: right,
                y: bottom,
            }),
            self.point(Point { x: at.x, y: bottom }),
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Offset, Scale};
    use crate::units::MILLI;

    fn transform() -> Transform {
        Transform::IDENTITY
    }

    #[test]
    fn nothing_done_to_a_clip_leaves_it_where_the_fit_put_it() {
        let canvas = Size::of(1920, 1080);
        let placed = Placement::of(transform(), canvas);
        assert_eq!(placed.centre_offset(), (0.0, 0.0));
        assert_eq!(placed.map(), Affine::IDENTITY);
    }

    #[test]
    fn a_fit_is_as_large_as_fits_and_centred() {
        let (at, size) = fitted(Size::of(1920, 1080), Size::of(1000, 1000));
        assert!((size.width - 1000.0).abs() < 1e-9, "{size:?}");
        assert!((size.height - 562.5).abs() < 1e-9, "{size:?}");
        assert!(at.x.abs() < 1e-9, "{at:?}");
        assert!((at.y - 218.75).abs() < 1e-9, "{at:?}");
    }

    #[test]
    fn position_moves_the_picture_by_itself() {
        let moved = Transform {
            position: Offset {
                x: 100 * MILLI,
                y: -50 * MILLI,
            },
            ..transform()
        };
        let placed = Placement::of(moved, Size::of(1920, 1080));
        assert_eq!(placed.centre_offset(), (100.0, -50.0));
    }

    #[test]
    fn scale_about_an_offset_anchor_moves_the_centre_too() {
        // Position places the anchor, so with no position the anchor sits at the
        // frame's centre: the picture is already 100px left of where it was. Doubling
        // about that anchor doubles the distance, which takes the centre to -200.
        let scaled = Transform {
            anchor: Offset {
                x: 100 * MILLI,
                y: 0,
            },
            scale: Scale {
                x: 2 * MILLI,
                y: 2 * MILLI,
            },
            ..transform()
        };
        let (dx, dy) = Placement::of(scaled, Size::of(1920, 1080)).centre_offset();
        assert!((dx - -200.0).abs() < 1e-9, "{dx}");
        assert!(dy.abs() < 1e-9, "{dy}");
    }

    #[test]
    fn rotation_is_clockwise_because_y_counts_down() {
        let turned = Transform {
            rotation: 90 * MILLI,
            ..transform()
        };
        let placed = Placement::of(turned, Size::of(1000, 1000));
        // A point to the right of centre goes below it.
        let moved = placed.point(Point { x: 600.0, y: 500.0 });
        assert!((moved.x - 500.0).abs() < 1e-9, "{moved:?}");
        assert!((moved.y - 600.0).abs() < 1e-9, "{moved:?}");
    }

    #[test]
    fn composing_in_the_other_order_is_not_the_same_map() {
        let scale = Affine::scaling(2.0, 2.0);
        let shift = Affine::translation(10.0, 0.0);
        assert_ne!(scale.then(shift), shift.then(scale));
        assert_eq!(scale.then(shift).apply(Point { x: 1.0, y: 0.0 }).x, 12.0);
        assert_eq!(shift.then(scale).apply(Point { x: 1.0, y: 0.0 }).x, 22.0);
    }
}
