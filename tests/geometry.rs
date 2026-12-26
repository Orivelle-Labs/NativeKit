//! Numeric placement contracts independent of the host window system.

#![cfg(feature = "geometry")]

use orivelle_native::geometry::{
    Alignment, Arrow, GeometryError, Grid, Options, Placement, Rect, Side, Size, place,
};

const DESKTOP: Rect = Rect::new(0., 0., 1920., 1080.);
const BOTTOM: Rect = Rect::new(0., 0., 1920., 1032.);
const TOP: Rect = Rect::new(0., 48., 1920., 1032.);
const LEFT: Rect = Rect::new(48., 0., 1872., 1080.);
const RIGHT: Rect = Rect::new(0., 0., 1872., 1080.);

// A display adapter supplies the side and its preferred alignment. These
// vectors deliberately exercise two different policies on the same desktop.
fn panel(side: Side, vertical_alignment: Alignment) -> Options {
    Options {
        side,
        alignment: match side {
            Side::Above | Side::Below => vertical_alignment,
            Side::Left | Side::Right => Alignment::End,
        },
        margin: 8.,
        gap: 8.,
        ..Options::default()
    }
}

#[test]
fn align_to_the_work_area_end_or_the_anchor_end() {
    for (side, work, anchor, x, y) in [
        (
            Side::Above,
            BOTTOM,
            Rect::new(1664., 1032., 24., 24.),
            1512.,
            464.,
        ),
        (
            Side::Above,
            BOTTOM,
            Rect::new(1664., 948., 24., 24.),
            1512.,
            380.,
        ),
        (Side::Below, TOP, Rect::new(1664., 0., 24., 48.), 1512., 56.),
        (Side::Right, LEFT, Rect::new(0., 1000., 48., 24.), 56., 464.),
        (
            Side::Left,
            RIGHT,
            Rect::new(1872., 1000., 48., 24.),
            1464.,
            464.,
        ),
    ] {
        let options = panel(side, Alignment::WorkAreaEnd);
        let result = place(anchor, work, Size::new(400., 560.), options).unwrap();
        assert_eq!(result.rect, Rect::new(x, y, 400., 560.));
        assert_eq!(result.arrow_offset, None);
    }
}

#[test]
fn logical_coordinates_round_trip_on_a_negative_origin_high_dpi_display() {
    let scale = 1.5;
    let work = Rect::new(-2560. / scale, -200. / scale, 2560. / scale, 1380. / scale);
    let anchor = Rect::new(-180. / scale, 1180. / scale, 36. / scale, 36. / scale);
    let options = panel(Side::Above, Alignment::WorkAreaEnd);
    let p = place(anchor, work, Size::new(400., 1800.), options)
        .unwrap()
        .rect;
    assert_eq!(p.width * scale, 600.);
    assert_eq!(p.x * scale, -612.);
    assert_eq!(p.y * scale, -188.);
    assert_eq!((p.y + p.height) * scale, 1168.);
}

#[test]
fn fractional_bounds_hold_when_the_extent_is_added_back() {
    let anchor = Rect::new(0., 0., 0., 0.);
    let size = Size::new(366., 438.);
    let options = Options {
        alignment: Alignment::WorkAreaEnd,
        ..Options::default()
    };
    let work = Rect::new(-3072., 0., 1092.8, 800.);
    let p = place(anchor, work, size, options).unwrap().rect;
    assert_eq!(p.width, size.width);
    let slack = (work.x + work.width) - (p.x + p.width);
    assert!((0.0..1e-12).contains(&slack));

    // Near zero, subtracting the full width can yield a limit below the origin.
    let work = Rect::new(f64::EPSILON / 4., 0.1, 1., 5.);
    let options = Options {
        margin: 1e-16,
        ..options
    };
    let p = place(anchor, work, size, options).unwrap().rect;
    assert_eq!((p.x, p.width), (work.x, work.width));
    assert!(p.y >= work.y + options.margin && p.y + p.height <= work.y + work.height);
}

#[test]
fn fractional_arrow_stays_within_the_panel() {
    let anchor = Rect::new(1920., 0., 0., 0.);
    let arrow = Arrow {
        extent: 18.4,
        inset: 0.,
    };
    let options = Options {
        arrow: Some(arrow),
        ..Options::default()
    };
    let p = place(anchor, DESKTOP, Size::new(83.2, 100.), options).unwrap();
    let end = p.arrow_offset.unwrap() + arrow.extent;
    assert!((0.0..1e-12).contains(&(p.rect.width - end)));
}

#[test]
fn round_edges_or_place_in_pixels_at_125_percent_scale() {
    let scale = 1.25;
    let anchor = Rect::new(0., 0., 0., 0.);
    let options = Options {
        alignment: Alignment::WorkAreaEnd,
        ..Options::default()
    };
    let work = Rect::new(0., 0., DESKTOP.width / scale, DESKTOP.height / scale);
    let size = Size::new(366., 438.);
    let logical = place(anchor, work, size, options).unwrap().rect;
    let left = (logical.x * scale).round();
    let right = ((logical.x + logical.width) * scale).round();
    assert_eq!((left, right - left), (1463., 457.));

    let size = Size::new((size.width * scale).round(), (size.height * scale).round());
    let options = Options {
        grid: Grid::WholePixels,
        ..options
    };
    let physical = place(anchor, DESKTOP, size, options).unwrap().rect;
    assert_eq!((physical.x, physical.width), (1462., 458.));
    assert_eq!(physical.x + physical.width, right);
    assert_eq!(right, DESKTOP.width);
}

#[test]
fn offset_anchor_and_arrow_follow_the_fitted_panel() {
    let options = Options {
        alignment: Alignment::FromEnd(136.),
        margin: 8.,
        gap: 2.,
        arrow: Some(Arrow {
            extent: 32.,
            inset: 24.,
        }),
        ..Options::default()
    };
    for (anchor, work, height, rect, offset) in [
        (
            Rect::new(1400., 0., 24., 24.),
            Rect::new(0., 25., 1440., 875.),
            650.,
            Rect::new(1032., 33., 400., 650.),
            344.,
        ),
        (
            Rect::new(-600., -125., 24., 24.),
            Rect::new(-1920., -100., 1920., 500.),
            900.,
            Rect::new(-852., -92., 400., 484.),
            248.,
        ),
    ] {
        let p = place(anchor, work, Size::new(400., height), options).unwrap();
        assert_eq!(
            p,
            Placement {
                rect,
                arrow_offset: Some(offset)
            }
        );
    }
}

#[test]
fn centered_panels_avoid_docked_autohidden_and_overflow_icons() {
    for (side, work, anchor, x, y) in [
        (
            Side::Above,
            BOTTOM,
            Rect::new(1880., 1040., 24., 24.),
            1546.,
            586.,
        ),
        (
            Side::Above,
            BOTTOM,
            Rect::new(1880., 924., 24., 24.),
            1546.,
            478.,
        ),
        (
            Side::Above,
            DESKTOP,
            Rect::new(1800., 1056., 24., 24.),
            1546.,
            610.,
        ),
        (Side::Below, TOP, Rect::new(1880., 8., 24., 24.), 1546., 56.),
        (Side::Right, LEFT, Rect::new(8., 924., 24., 24.), 56., 510.),
        (
            Side::Left,
            RIGHT,
            Rect::new(1880., 924., 24., 24.),
            1498.,
            510.,
        ),
    ] {
        let options = Options {
            grid: Grid::WholePixels,
            ..panel(side, Alignment::Center)
        };
        let p = place(anchor, work, Size::new(366., 438.), options).unwrap();
        assert_eq!(p.rect, Rect::new(x, y, 366., 438.));
    }
}

#[test]
fn physical_pixels_use_the_target_scale_and_fit_small_displays() {
    for (scale, anchor, work, expected) in [
        (
            1.5,
            Rect::new(-88., 1192., 36., 36.),
            Rect::new(-2560., -200., 2560., 1380.),
            Rect::new(-561., 511., 549., 657.),
        ),
        (
            2.,
            Rect::new(-640., -32., 32., 32.),
            Rect::new(-640., -800., 640., 800.),
            Rect::new(-624., -784., 608., 768.),
        ),
    ] {
        let options = Options {
            side: Side::Above,
            grid: Grid::WholePixels,
            margin: 8. * scale,
            gap: 8. * scale,
            ..Options::default()
        };
        let size = Size::new(366. * scale, 438. * scale);
        assert_eq!(place(anchor, work, size, options).unwrap().rect, expected);
    }
}

#[test]
fn center_on_a_point_on_the_selected_display() {
    for (x, y, work, expected) in [
        (
            700.,
            25.,
            Rect::new(0., 25., 1440., 875.),
            Rect::new(517., 33., 366., 438.),
        ),
        (
            -10.,
            0.,
            Rect::new(-1280., 0., 1280., 900.),
            Rect::new(-374., 8., 366., 438.),
        ),
        (
            0.,
            -755.,
            Rect::new(0., -755., 320., 400.),
            Rect::new(8., -747., 304., 384.),
        ),
    ] {
        let anchor = Rect::new(x, y, 0., 0.);
        let options = panel(Side::Below, Alignment::Center);
        let p = place(anchor, work, Size::new(366., 438.), options).unwrap();
        assert_eq!(p.rect, expected);
    }
}

#[test]
fn integer_centering_truncates_the_signed_delta_before_translation() {
    let work = Rect::new(-200., -200., 400., 400.);
    let size = Size::new(11., 7.);
    for (x, width, fractional, integer) in [
        (-50., 4., -53.5, -53.),
        (50., 4., 46.5, 47.),
        (-50., 18., -46.5, -47.),
        (50., 18., 53.5, 53.),
    ] {
        let anchor = Rect::new(x, 5., width, 1.);
        for (grid, expected) in [(Grid::Fractional, fractional), (Grid::WholePixels, integer)] {
            let options = Options {
                grid,
                ..Options::default()
            };
            assert_eq!(place(anchor, work, size, options).unwrap().rect.x, expected);
        }
    }
}

#[test]
fn horizontal_openings_measure_arrow_offsets_from_the_top() {
    let options = Options {
        side: Side::Right,
        alignment: Alignment::Start,
        gap: 2.5,
        margin: 4.,
        arrow: Some(Arrow {
            extent: 8.,
            inset: 6.,
        }),
        ..Options::default()
    };
    let anchor = Rect::new(1., 3., 7., 8.);
    let p = place(anchor, DESKTOP, Size::new(80., 20.), options).unwrap();
    assert_eq!(p.rect, Rect::new(10.5, 4., 80., 20.));
    assert_eq!(p.arrow_offset, Some(6.));
    let small = place(anchor, DESKTOP, Size::new(80., 19.), options).unwrap();
    assert_eq!(small.arrow_offset, None);
}

#[test]
fn whole_pixel_panels_stay_inside_3840_display_configurations() {
    let mut checked = 0;
    for scale in [1_f64, 1.25, 1.5, 1.75, 2.] {
        let preferred = Size::new((366. * scale).round(), (438. * scale).round());
        let icon = 24. * scale;
        for (x, y) in [(-2560., -1440.), (0., 0.), (1920., 1080.)] {
            for w in [1., 2., 15., 16., 17., 19., 192., 1920.] {
                for h in [1., 2., 15., 16., 17., 20., 400., 1080.] {
                    let work = Rect::new(x, y, w, h);
                    for (side, ax, ay) in [
                        (Side::Above, x + w - icon, y + h),
                        (Side::Below, x, y - icon),
                        (Side::Right, x - icon, y + h - icon),
                        (Side::Left, x + w, y),
                    ] {
                        let anchor = Rect::new(ax, ay, icon, icon);
                        let options = Options {
                            grid: Grid::WholePixels,
                            margin: 8. * scale,
                            gap: 8. * scale,
                            ..panel(side, Alignment::Center)
                        };
                        let p = place(anchor, work, preferred, options).unwrap().rect;
                        assert!(
                            p.width > 0.
                                && p.height > 0.
                                && p.x >= x
                                && p.y >= y
                                && p.x + p.width <= x + w
                                && p.y + p.height <= y + h,
                            "{p:?} outside {work:?} at {scale}x on {side:?}"
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 3840);
}

#[test]
fn excessive_margins_still_leave_a_positive_panel_inside_tiny_work_areas() {
    let anchor = Rect::new(-900., 200., 16., 8.);
    for grid in [Grid::WholePixels, Grid::Fractional] {
        for side in [Side::Above, Side::Below, Side::Left, Side::Right] {
            let options = Options {
                side,
                grid,
                margin: 100.,
                gap: 50.,
                alignment: Alignment::FromEnd(200.),
                ..Options::default()
            };
            for n in 1..=8 {
                let work = Rect::new(-9., -7., f64::from(n), f64::from(9 - n));
                let p = place(anchor, work, Size::new(50., 100.), options)
                    .unwrap()
                    .rect;
                assert!(p.x >= work.x && p.y >= work.y && p.width >= 1. && p.height >= 1.);
                assert!(p.x + p.width <= work.x + work.width);
                assert!(p.y + p.height <= work.y + work.height);
            }
        }
    }
    let tiny = Rect::new(-0.25, -0.5, 0.25, 0.5);
    let options = panel(Side::Above, Alignment::End);
    assert_eq!(
        place(anchor, tiny, Size::new(1., 1.), options)
            .unwrap()
            .rect,
        tiny
    );
}

#[test]
fn reject_invalid_dimensions_distances_and_unrepresentable_edges() {
    let anchor = Rect::new(40., 40., 0., 0.);
    let size = Size::new(30., 20.);
    let defaults = Options::default();
    for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, -1.] {
        assert_eq!(
            place(
                Rect {
                    width: value,
                    ..anchor
                },
                DESKTOP,
                size,
                defaults
            ),
            Err(GeometryError::InvalidAnchor)
        );
        assert_eq!(
            place(
                anchor,
                Rect {
                    height: value,
                    ..DESKTOP
                },
                size,
                defaults
            ),
            Err(GeometryError::InvalidWorkArea)
        );
        assert_eq!(
            place(anchor, DESKTOP, Size::new(value, 1.), defaults),
            Err(GeometryError::InvalidSize)
        );
        for options in [
            Options {
                margin: value,
                ..defaults
            },
            Options {
                gap: value,
                ..defaults
            },
            Options {
                alignment: Alignment::FromEnd(value),
                ..defaults
            },
            Options {
                arrow: Some(Arrow {
                    extent: value,
                    inset: 0.,
                }),
                ..defaults
            },
            Options {
                arrow: Some(Arrow {
                    extent: 0.,
                    inset: value,
                }),
                ..defaults
            },
        ] {
            assert_eq!(
                place(anchor, DESKTOP, size, options),
                Err(GeometryError::InvalidOptions)
            );
        }
    }
    assert_eq!(
        place(anchor, anchor, size, defaults),
        Err(GeometryError::InvalidWorkArea)
    );
    assert_eq!(
        place(anchor, DESKTOP, Size::new(10., 0.), defaults),
        Err(GeometryError::InvalidSize)
    );
    let pixels = Options {
        grid: Grid::WholePixels,
        ..defaults
    };
    assert_eq!(
        place(Rect { x: 0.5, ..anchor }, DESKTOP, size, pixels),
        Err(GeometryError::InvalidAnchor)
    );
    assert_eq!(
        place(anchor, DESKTOP, Size::new(f64::MIN_POSITIVE, 1.), defaults),
        Err(GeometryError::Unrepresentable)
    );
}
