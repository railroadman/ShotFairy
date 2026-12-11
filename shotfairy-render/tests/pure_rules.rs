//! Public-API coverage for the render crate: colours, geometry, imaging, marks, canvas and the surface.

use shotfairy_core::models::{AnnotationFill, AnnotationKind, AnnotationLineStyle, AnnotationShape, AnnotationItem, CaptureItem, NormalizedPoint};
use shotfairy_render::blur;
use shotfairy_render::canvas::{self, BlurCache, CanvasView};
use shotfairy_render::color::{hsv_to_rgb, rgb_to_hsv, Accent, Color};
use shotfairy_render::export;
use shotfairy_render::geometry::{self, editor, pixel_margins, resize, IntRect, NoteBadge, Pt, Rect};
use shotfairy_render::mark::{EditorTool, Mark};
use shotfairy_render::paint::{self, Cap, Pen};
use shotfairy_render::surface::Cursor;
use shotfairy_render::text::{self, marks, Face};
use shotfairy_render::RgbaImage;
use tiny_skia::Pixmap;

fn white(width: u32, height: u32) -> RgbaImage {
    RgbaImage::filled(width, height, [255, 255, 255, 255])
}

fn count_non_white(pixmap: &Pixmap) -> usize {
    pixmap.pixels().iter().filter(|p| (p.red(), p.green(), p.blue()) != (255, 255, 255)).count()
}

fn white_pixmap(width: u32, height: u32) -> Pixmap {
    let mut pixmap = Pixmap::new(width, height).unwrap();
    pixmap.fill(tiny_skia::Color::WHITE);
    pixmap
}

fn mark(kind: EditorTool, points: &[Pt]) -> Mark {
    let mut m = Mark::new(kind);
    m.points = points.to_vec();
    m.color = Color::rgb(200, 30, 30);
    m.thickness = 4.0;
    m
}

fn canvas_view(image: (u32, u32), target: Rect) -> CanvasView {
    CanvasView {
        image_width: image.0,
        image_height: image.1,
        target,
        accent: Accent::FALLBACK,
        include_selection: true,
        editing_text_id: None,
        anchor_hover: None,
    }
}

#[test]
fn colors_parse_format_and_convert() {
    assert_eq!(Color::parse("#FF3B30"), Some(Color::rgb(255, 59, 48)));
    assert_eq!(Color::parse("#80FF3B30"), Some(Color::argb(128, 255, 59, 48)));
    assert_eq!(Color::parse("not a colour"), None);
    assert_eq!(Color::rgb(255, 59, 48).to_rgb_hex(), "#FF3B30");
    assert_eq!(Color::argb(128, 255, 59, 48).to_argb_hex(), "#80FF3B30");
    assert_eq!(Color::BLACK.with_alpha(7).a, 7);
    let [r, g, b, a] = Color::argb(255, 255, 0, 0).premultiplied();
    assert!((r - 1.0).abs() < 1e-6 && g == 0.0 && b == 0.0 && (a - 1.0).abs() < 1e-6);
    assert!((Color::rgb(10, 20, 30).to_skia().red() * 255.0 - 10.0).abs() < 0.5);

    for (h, s, v) in [(0.0, 1.0, 1.0), (120.0, 0.5, 0.25), (240.0, 0.0, 0.8), (300.0, 0.7, 0.6)] {
        let c = hsv_to_rgb(h, s, v);
        let (_, s2, v2) = rgb_to_hsv(c);
        assert!((v2 - v).abs() < 0.02, "value round trip for {h} {s} {v}");
        assert!((s2 - s).abs() < 0.02, "saturation round trip for {h} {s} {v}");
    }
    assert_eq!(rgb_to_hsv(Color::BLACK), (0.0, 0.0, 0.0));
}

#[test]
fn accent_shader_is_built_for_solid_and_gradient() {
    let _ = Accent::solid(Color::rgb(1, 2, 3)).shader(0.0, 0.0, 10.0, 10.0);
    assert_eq!(Accent::FALLBACK.end, None);
    let gradient = Accent { start: Color::rgb(0, 0, 0), end: Some(Color::WHITE) };
    let _ = gradient.shader(0.0, 0.0, 10.0, 10.0);
    let _ = gradient.shader(5.0, 5.0, 5.0, 5.0);
}

#[test]
fn geometry_points_and_rects() {
    let a = Pt::new(3.0, 4.0);
    assert_eq!(a.length(), 5.0);
    assert_eq!(a.length_squared(), 25.0);
    assert_eq!(a.dot(Pt::new(1.0, 0.0)), 3.0);
    assert!((a.normalized().length() - 1.0).abs() < 1e-9);
    assert_eq!(Pt::new(0.0, 0.0).normalized(), Pt::new(0.0, 0.0));
    let _ = a.to_skia();

    let r = Rect::from_points(Pt::new(10.0, 20.0), Pt::new(0.0, 0.0));
    assert_eq!((r.left(), r.top(), r.right(), r.bottom()), (0.0, 0.0, 10.0, 20.0));
    assert_eq!(r.center(), Pt::new(5.0, 10.0));
    assert_eq!(r.top_left(), Pt::new(0.0, 0.0));
    assert_eq!(r.bottom_right(), Pt::new(10.0, 20.0));
    assert!(r.contains(Pt::new(5.0, 5.0)) && !r.contains(Pt::new(50.0, 5.0)));
    assert!(r.intersects(&Rect::from_points(Pt::new(9.0, 19.0), Pt::new(30.0, 30.0))));
    assert!(!r.intersects(&Rect::from_points(Pt::new(11.0, 0.0), Pt::new(30.0, 30.0))));
    assert_eq!(Rect::bounding(vec![Pt::new(1.0, 1.0), Pt::new(4.0, 9.0)]).unwrap().bottom(), 9.0);
    assert!(Rect::bounding(Vec::new()).is_none());
    let grown = r.inflate(2.0, 3.0);
    assert_eq!((grown.left(), grown.top()), (-2.0, -3.0));

    let ir = IntRect::from_bounds(Rect::from_points(Pt::new(-5.0, -5.0), Pt::new(500.0, 500.0)), 100, 80);
    assert!(ir.width <= 100 && ir.height <= 80);

    let badge = NoteBadge { center: Pt::new(10.0, 10.0), radius: 5.0 };
    assert!(badge.contains(Pt::new(12.0, 10.0), 0.0));
    assert!(!badge.contains(Pt::new(30.0, 10.0), 0.0));
}

#[test]
fn geometry_labels_leaders_and_margins() {
    assert!(geometry::screen_diameter("12") > 0.0 && geometry::export_diameter("12") > 0.0);
    assert!(geometry::export_scale("12") > 0.0 && geometry::export_leader_thickness("12") > 0.0);
    let margins = pixel_margins(vec![(Pt::new(50.0, 50.0), None, "1")], 100.0, 100.0);
    assert!(margins.is_empty());
    assert!(pixel_margins(Vec::new(), 100.0, 100.0).is_empty());
    let bounds = Rect::from_points(Pt::new(0.0, 0.0), Pt::new(100.0, 100.0));
    assert!(geometry::try_leader(bounds, NoteBadge { center: Pt::new(150.0, 50.0), radius: 5.0 }, 2.0).is_some());
    assert!(geometry::try_leader(bounds, NoteBadge { center: Pt::new(50.0, 50.0), radius: 5.0 }, 2.0).is_none());
    assert!(geometry::arrow_control_point(Pt::new(0.0, 0.0), Pt::new(10.0, 0.0)).x.is_finite());
    assert!(geometry::arrow_shaft(Pt::new(0.0, 0.0), Pt::new(100.0, 0.0), "line").len() >= 2);
    assert!(geometry::arrow_shaft(Pt::new(0.0, 0.0), Pt::new(100.0, 0.0), "curve").len() >= 2);
    assert_eq!(geometry::distance_to_segment(Pt::new(0.0, 0.0), Pt::new(10.0, 0.0), Pt::new(5.0, 3.0)), 3.0);
    assert_eq!(geometry::distance_to_polyline(&[Pt::new(0.0, 0.0), Pt::new(10.0, 0.0), Pt::new(10.0, 10.0)], Pt::new(12.0, 5.0)), 2.0);
}

#[test]
fn editor_fit_and_zoom_geometry() {
    assert_eq!(editor::fit(200.0, 100.0, 100.0, 100.0), 0.5);
    assert_eq!(editor::fit(0.0, 100.0, 100.0, 100.0), 1.0);
    let placed = editor::place_capture((200.0, 100.0), Rect::from_points(Pt::new(0.0, 0.0), Pt::new(800.0, 600.0)), (300.0, 80.0), 8.0, 10.0);
    assert!(placed.width > 0.0 && placed.height > 0.0);
    let clamped = editor::clamp_offset((200.0, 100.0), 1.0, (100.0, 100.0), Pt::new(500.0, 500.0));
    assert_eq!(clamped, Pt::new(100.0, 0.0), "a picture wider than the viewport pans to its limit; a smaller one is centred");
    let zoomed = editor::zoom_around(Pt::new(50.0, 50.0), Pt::new(0.0, 0.0), 1.0, 2.0);
    assert!(zoomed.x.is_finite() && zoomed.y.is_finite());
    let fitted = editor::fit_rect(200.0, 100.0, 300.0, 300.0, 10.0);
    assert!(fitted.width <= 300.0 && fitted.height <= 300.0);
}

#[test]
fn resize_handles_keep_minimum_and_limits() {
    let bounds = Rect::from_points(Pt::new(0.0, 0.0), Pt::new(100.0, 100.0));
    let corners = resize::corners(bounds);
    assert_eq!(corners[0], Pt::new(0.0, 0.0));
    assert_eq!(corners[2], Pt::new(100.0, 100.0));
    assert_eq!(resize::hit_corner(bounds, Pt::new(1.0, 1.0), 3.0), Some(0));
    assert_eq!(resize::hit_corner(bounds, Pt::new(50.0, 50.0), 3.0), None);
    let limit = Rect::from_points(Pt::new(-100.0, -100.0), Pt::new(300.0, 300.0));
    let grown = resize::resize(bounds, 2, Pt::new(150.0, 150.0), limit, 10.0);
    assert!(grown.width > 100.0);
    let shrunk = resize::resize(bounds, 2, Pt::new(1.0, 1.0), limit, 10.0);
    assert!(shrunk.width >= 10.0 && shrunk.height >= 10.0);
    assert_eq!(resize::map(Pt::new(50.0, 50.0), bounds, bounds), Pt::new(50.0, 50.0));
}

#[test]
fn blur_coverage_and_apply() {
    assert!(blur::radius_for(100.0, 100.0) >= 1);
    assert!(blur::corner_radius(100.0, 50.0) >= 0.0);
    assert!(blur::coverage(AnnotationShape::Rectangle, 100.0, 50.0, 50.0, 25.0) > 0.0);
    assert_eq!(blur::coverage(AnnotationShape::Rectangle, 100.0, 50.0, 500.0, 25.0), 1.0);
    assert!(blur::coverage(AnnotationShape::Ellipse, 100.0, 100.0, 50.0, 50.0) > 0.0);
    assert!(blur::coverage(AnnotationShape::Rounded, 100.0, 100.0, 0.5, 0.5) <= 1.0);

    let mut image = RgbaImage::filled(40, 40, [0, 0, 0, 255]);
    image.to_bgra();
    blur::apply(&mut image, IntRect { x: 0, y: 0, width: 40, height: 40 }, 3, AnnotationShape::Rectangle);
    assert_eq!(image.width, 40);
}

#[test]
fn image_png_round_trip_and_pixmap_conversion() {
    let image = RgbaImage::filled(8, 6, [10, 20, 30, 255]);
    let png = image.encode_png().unwrap();
    let decoded = RgbaImage::decode_png(&png).unwrap();
    assert_eq!((decoded.width, decoded.height), (8, 6));
    assert_eq!(decoded.to_bgra(), image.to_bgra());
    assert!(RgbaImage::decode_png(b"not png").is_err());
    let back = RgbaImage::from_pixmap(&image.to_pixmap());
    assert_eq!(back.width, 8);
    let bgra = RgbaImage::from_bgra(2, 1, &[0, 0, 255, 255, 255, 0, 0, 255]);
    assert_eq!(&bgra.to_bgra()[..4], &[0, 0, 255, 255]);
}

#[test]
fn text_measures_and_draws() {
    let small = text::measure("Hi", 14.0, Face::VariableText);
    let big = text::measure("Hi there, longer text", 40.0, Face::VariableText);
    assert!(big.width > small.width && big.height > 0.0);
    assert!(text::measure("Hi", 14.0, Face::SegoeBold).width > 0.0);
    assert!(text::measure("Hi", 14.0, Face::VariableTextSemiBold).width > 0.0);
    assert!(text::measure("Hi", 14.0, Face::Segoe).width > 0.0);
    let mut pixmap = white_pixmap(120, 60);
    text::draw(&mut pixmap, "Hello", 24.0, Face::SegoeBold, Color::BLACK, 4.0, 30.0);
    assert!(count_non_white(&pixmap) > 0);
    assert!(marks::clamp(1000.0) <= marks::MAXIMUM_FONT_SIZE);
    assert!(marks::clamp(0.0) >= marks::MINIMUM_FONT_SIZE);
    let (w, h) = marks::measure_mark("Label", 16.0);
    assert!(w > 0.0 && h > 0.0);
}

#[test]
fn paint_primitives_draw_visible_pixels() {
    let mut pixmap = white_pixmap(100, 100);
    let pen = Pen::new(Color::rgb(200, 0, 0), 4.0);
    let round = Pen::round(Color::rgb(0, 200, 0), 3.0, AnnotationLineStyle::Dashed);
    let _ = (Cap::Round, round.clone());
    paint::stroke_path(&mut pixmap, &paint::line(Pt::new(5.0, 5.0), Pt::new(90.0, 90.0)).unwrap(), &pen);
    assert!(count_non_white(&pixmap) > 0);
    let highlight = paint::polylines([&[Pt::new(10.0, 80.0), Pt::new(60.0, 80.0)][..]]).unwrap();
    paint::draw_highlight(&mut pixmap, &highlight, Color::rgb(255, 255, 0), 8.0);
    paint::fill_color_path(&mut pixmap, &paint::ellipse_path(Pt::new(70.0, 20.0), 8.0, 6.0).unwrap(), Color::rgb(0, 0, 255));
    paint::draw_arrow(&mut pixmap, Pt::new(10.0, 10.0), Pt::new(60.0, 40.0), Color::BLACK, 3.0, "curve", AnnotationLineStyle::Solid);
    paint::draw_arrow(&mut pixmap, Pt::new(10.0, 10.0), Pt::new(60.0, 40.0), Color::BLACK, 3.0, "line", AnnotationLineStyle::Dotted);
    let box_rect = Rect::from_points(Pt::new(20.0, 20.0), Pt::new(50.0, 50.0));
    paint::draw_box_shape(&mut pixmap, Some(Color::rgb(9, 9, 9)), Some(&pen), AnnotationShape::Rectangle, box_rect, 1.0);
    paint::draw_box_shape(&mut pixmap, None, None, AnnotationShape::Ellipse, box_rect, 1.0);
    paint::draw_box_shape(&mut pixmap, None, None, AnnotationShape::Rounded, box_rect, 1.0);
    assert!(paint::rect_path(box_rect).is_some());
    assert!(paint::rounded_rect_path(Rect::from_points(Pt::new(0.0, 0.0), Pt::new(40.0, 40.0)), 6.0).is_some());
    assert_eq!(paint::shape_fill(Color::BLACK, AnnotationFill::Solid), Some(Color::BLACK));
    assert_eq!(paint::shape_fill(Color::BLACK, AnnotationFill::None), None);
    assert!(paint::outline_color(AnnotationFill::Translucent, Color::BLACK).is_some());
    assert_eq!(paint::pattern_for(false, AnnotationLineStyle::Dashed), AnnotationLineStyle::Solid);
    assert_eq!(paint::pattern_for(true, AnnotationLineStyle::Dotted), AnnotationLineStyle::Dotted);
    assert!(paint::device_scale() > 0.0);
    assert_eq!(paint::with_device_scale(2.0, paint::device_scale), 2.0);
    let _ = paint::device_transform();
    let accent = Accent::solid(Color::rgb(1, 1, 1));
    paint::fill_accent_ellipse(&mut pixmap, &accent, Pt::new(30.0, 30.0), 4.0);
    paint::stroke_accent_line(&mut pixmap, &accent, Pt::new(0.0, 0.0), Pt::new(99.0, 99.0), 2.0);
    paint::stroke_accent_path(&mut pixmap, &accent, &paint::rect_path(box_rect).unwrap(), 2.0, None);
    paint::stroke_path_with_opacity(&mut pixmap, &paint::line(Pt::new(0.0, 99.0), Pt::new(99.0, 0.0)).unwrap(), &pen, 0.5);
    let _ = paint::shader_paint(accent.shader(0.0, 0.0, 10.0, 10.0));
}

#[test]
fn marks_convert_to_core_and_back() {
    let kinds = [
        EditorTool::Arrow,
        EditorTool::Line,
        EditorTool::Rectangle,
        EditorTool::Pen,
        EditorTool::Highlight,
        EditorTool::Text,

        EditorTool::Blur,
        EditorTool::Comment,
    ];
    for kind in kinds {
        let mut m = mark(kind, &[Pt::new(10.0, 10.0), Pt::new(60.0, 40.0)]);
        m.label = "3".into();
        m.text = "text".into();
        m.note = "note".into();
        m.note_offset = Some(Pt::new(5.0, -5.0));
        let core = m.to_core(200, 100);
        let back = Mark::from_core(&core, 200, 100);
        assert_eq!(back.kind, kind, "kind round trip for {kind:?}");
    }
    let pen = mark(EditorTool::Pen, &[Pt::new(1.0, 1.0), Pt::new(5.0, 5.0)]);
    assert!(pen.bounds().is_some());
    assert!(!pen.is_blurred());
    assert!(mark(EditorTool::Blur, &[Pt::new(1.0, 1.0)]).is_blurred());
    assert!(EditorTool::Pen.is_path() && !EditorTool::Arrow.is_path());
    assert!(EditorTool::Arrow.takes_line_style() && !EditorTool::Text.takes_line_style());
    assert_eq!(mark(EditorTool::Line, &[]).drawn_arrow_style(), "line");
    assert_eq!(mark(EditorTool::Arrow, &[]).drawn_arrow_style(), mark(EditorTool::Arrow, &[]).arrow_style);
    assert!(mark(EditorTool::Highlight, &[Pt::new(0.0, 0.0), Pt::new(1.0, 1.0)]).path_segments().count() >= 1);
    assert_eq!(AnnotationKind::Arrow, AnnotationKind::default());
}

#[test]
fn canvas_view_maps_and_draws_marks() {
    let view = canvas_view((100, 50), Rect::from_points(Pt::new(10.0, 10.0), Pt::new(210.0, 110.0)));
    assert_eq!(view.scale(), 2.0);
    let p = view.map(Pt::new(3.0, 4.0));
    let back = view.unmap(p);
    assert!((back.x - 3.0).abs() < 1e-9 && (back.y - 4.0).abs() < 1e-9);

    let m = mark(EditorTool::Rectangle, &[Pt::new(10.0, 10.0), Pt::new(50.0, 30.0)]);
    assert!(view.display_bounds(&m).is_some());
    let _ = canvas::badge_of(&m, &view);
    let mut pixmap = white_pixmap(240, 140);
    canvas::draw_mark(&mut pixmap, &m, &view, true, true);
    assert!(count_non_white(&pixmap) > 0);

    let mut note = mark(EditorTool::Comment, &[Pt::new(40.0, 20.0)]);
    note.label = "1".into();
    let mut note_pixmap = white_pixmap(240, 140);
    canvas::draw_note_badge(&mut note_pixmap, &note, &view);
    assert!(count_non_white(&note_pixmap) > 0);
    let _ = canvas::field_margin_of(&[note], 100.0, 50.0);
    assert!(canvas::has_resize_handles(&m));
}

#[test]
fn blur_cache_and_scene_render() {
    let source = RgbaImage::filled(60, 60, [40, 80, 120, 255]);
    let mut blurred_mark = mark(EditorTool::Blur, &[Pt::new(5.0, 5.0), Pt::new(40.0, 40.0)]);
    blurred_mark.shape = AnnotationShape::Rectangle;
    let marks_list = vec![blurred_mark, mark(EditorTool::Rectangle, &[Pt::new(10.0, 10.0), Pt::new(30.0, 30.0)])];

    let mut cache = BlurCache::default();
    assert!(cache.key().is_none() && cache.image().is_none());
    assert_eq!(cache.get(&source, 7, &marks_list, false).width, 60);
    assert!(cache.key().is_some());
    cache.get(&source, 7, &marks_list, true);
    cache.invalidate();
    assert!(cache.image().is_none());

    assert_eq!(canvas::apply_blur_marks(&source, &marks_list).width, 60);
    let rendered = canvas::render_annotated(&source, &marks_list, Accent::FALLBACK);
    assert_eq!((rendered.width(), rendered.height()), (60, 60));

    let mut target = white_pixmap(60, 60);
    let view = canvas_view((60, 60), Rect::from_points(Pt::new(0.0, 0.0), Pt::new(60.0, 60.0)));
    canvas::draw_scene(&mut target, &canvas::apply_blur_marks(&source, &marks_list).to_pixmap(), &marks_list, &view, true);
    assert!(count_non_white(&target) > 0);
}

#[test]
fn export_renders_capture_with_annotations() {
    let point = |x, y| NormalizedPoint { x, y };
    let capture = CaptureItem {
        pixel_width: 120,
        pixel_height: 80,
        dpi_x: 96.0,
        dpi_y: 96.0,
        annotations: vec![
            AnnotationItem {
                kind: AnnotationKind::Rectangle,
                points: vec![point(0.1, 0.1), point(0.5, 0.5)],
                stroke_color: "#FF3B30".into(),
                thickness: 3.0,
                font_size: 16.0,
                ..Default::default()
            },
            AnnotationItem {
                kind: AnnotationKind::Blur,
                points: vec![point(0.6, 0.2), point(0.9, 0.7)],
                stroke_color: "#000000".into(),
                thickness: 3.0,
                font_size: 16.0,
                ..Default::default()
            },
        ],
        ..Default::default()
    };
    let source = white(120, 80);
    let pixmap = export::render_capture(&capture, "1", &source, &Accent::FALLBACK);
    assert!(pixmap.width() >= 120 && pixmap.height() >= 80);
    assert!(count_non_white(&pixmap) > 0);
    let _ = export::margins_of(&capture, "1", 120, 80);
    let blurred = export::apply_blur_annotations(&source, &capture);
    assert_eq!(blurred.width, 120);
    let order = export::in_paint_order(&[1, 2, 3], |n| *n == 2);
    assert_eq!(order.len(), 3);
    let _ = export::ExportRenderer::new(Accent::FALLBACK);
}

#[test]
fn cursor_and_fit_text() {
    let mut m = mark(EditorTool::Text, &[Pt::new(10.0, 10.0)]);
    m.text = "Some label text".into();
    m.font_size = 18.0;
    shotfairy_render::surface::fit_text(&mut m);
    assert!(m.font_size > 0.0);
    assert_ne!(Cursor::Cross, Cursor::Hand);
    let _ = (Cursor::SizeNwse, Cursor::SizeNesw, Cursor::Arrow);
    let _ = AnnotationLineStyle::Solid;
}
