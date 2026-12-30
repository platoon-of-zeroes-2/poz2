use super::*;

fn canvas(eye: Vec3) -> FxCanvas {
    FxCanvas { eye, ..default() }
}

#[test]
fn a_sprite_faces_the_camera_and_one_with_an_axis_keeps_to_it() {
    let mut c = canvas(Vec3::new(3.0, 20.0, -12.0));
    let at = Vec3::new(1.0, 2.0, 4.0);
    c.sprite(Sheet::Glow, Sprite { at, size: Vec2::new(4.0, 2.0), roll: 0.7, ..default() });
    let axis = Vec3::new(1.0, 0.2, 0.4).normalize();
    c.sprite(Sheet::Glow, Sprite { at, size: Vec2::new(4.0, 2.0), axis: Some(axis), ..default() });
    let p: Vec<Vec3> = c.batches[Sheet::Glow as usize].pos.iter().map(|p| Vec3::from_array(*p)).collect();
    let to_eye = (c.eye - at).normalize();
    let along = |k: usize| p[k + 1] - p[k];
    let up = |k: usize| p[k + 3] - p[k];
    assert!(along(0).dot(to_eye).abs() < 1e-4 && up(0).dot(to_eye).abs() < 1e-4, "square to the view");
    assert!((along(0).length() - 4.0).abs() < 1e-4 && (up(0).length() - 2.0).abs() < 1e-4);
    assert!(along(4).normalize().dot(axis) > 0.9999, "+U runs along the axis");
    assert!(up(4).dot(to_eye).abs() < 1e-4, "and it is turned to the camera about it");
}

/// The band between two points of a jet is one strip: no gap, no overlap, whatever its bends.
#[test]
fn a_ribbon_has_no_seams() {
    let mut c = canvas(Vec3::new(0.0, 30.0, -10.0));
    let spine: Vec<SpinePoint> = (0..9)
        .map(|i| {
            let t = i as f32;
            SpinePoint { at: Vec3::new(t, 1.0 + (t * 0.9).sin(), t * t * 0.1), width: 0.2 + t * 0.2, u: t, tint: [1.0; 3], fade: 1.0, cover: 0.5 }
        })
        .collect();
    c.ribbon(Sheet::Core, &spine);
    assert_eq!(c.quads(Sheet::Core), 8);
    let b = &c.batches[Sheet::Core as usize];
    for q in 0..7 {
        let (this, next) = (q * 4, q * 4 + 4);
        assert_eq!((b.pos[this + 1], b.pos[this + 2]), (b.pos[next], b.pos[next + 3]), "piece {q}");
        assert_eq!(b.uv[this + 1], b.uv[next], "piece {q}: the picture runs on");
    }
}

#[test]
fn what_is_not_drawn_again_is_gone() {
    let mut c = canvas(Vec3::Y * 20.0);
    c.sprite(Sheet::Billow, Sprite::default());
    c.patch(Sheet::Crust, Vec2::ZERO, 2.0, 0.0, |x, _| x * 0.5, [1.0; 3], 1.0, 0.2);
    c.light(FxLight { key: 1, at: Vec3::ZERO, color: [1.0; 3], lumens: 1.0, range: 1.0, needed: false });
    assert_eq!((c.quads(Sheet::Billow), c.quads(Sheet::Crust), c.lights().len()), (1, 36, 1));
    let laid = c.batches[Sheet::Crust as usize].pos.iter().all(|p| (p[1] - p[0] * 0.5 - 0.12).abs() < 1e-4);
    assert!(laid, "a patch follows the slope");
    c.sprite(Sheet::Billow, Sprite { fade: 0.0, ..default() });
    assert_eq!(c.quads(Sheet::Billow), 1, "what cannot be seen costs nothing");
    c.wipe();
    assert_eq!((c.quads(Sheet::Billow), c.quads(Sheet::Crust), c.lights().len()), (0, 0, 0));
}

fn lamp(key: u64, x: f32, needed: bool) -> FxLight {
    FxLight { key, at: Vec3::new(x, 2.0, 0.0), color: [1.0; 3], lumens: 1.0e6, range: 20.0, needed }
}

#[test]
fn flares_are_lit_first_and_every_quality_keeps_to_its_lights() {
    let wanted: Vec<FxLight> = (0..9).map(|i| lamp(i, i as f32 * 10.0, i == 8)).collect();
    for quality in GraphicsQuality::ALL {
        let shown = pick_lights(&wanted, &[], Vec3::ZERO, quality);
        assert_eq!(shown.len(), lights_shown(quality), "{quality:?}");
        assert_eq!(shown[0].key, 8, "{quality:?}: the flare, however far");
        assert!(shown[1..].iter().map(|l| l.key).eq(0..shown.len() as u64 - 1), "{quality:?}: then the nearest");
    }
    let low = pick_lights(&wanted[..8], &[], Vec3::ZERO, GraphicsQuality::Low);
    assert!(low.is_empty(), "no flame spends a light on Low");
    // Two as good as each other do not swap from frame to frame.
    let pair: Vec<FxLight> = (0..6).map(|i| lamp(i, 30.0 + i as f32 * 0.1, false)).collect();
    let kept = pick_lights(&pair, &[5], Vec3::ZERO, GraphicsQuality::High);
    assert!(kept.iter().any(|l| l.key == 5));
}

/// A light nobody asks for any more fades within a quarter of a second and is hidden.
#[test]
fn no_light_outlives_its_flame() {
    let mut app = App::new();
    app.init_resource::<FxCanvas>().init_resource::<Time>().add_systems(Update, show_canvas_lights);
    for _ in 0..3 {
        app.world_mut().spawn((PointLight::default(), Transform::default(), Visibility::Hidden, CanvasLight::default()));
    }
    let frame = |app: &mut App, lamps: &[FxLight]| {
        let mut canvas = app.world_mut().resource_mut::<FxCanvas>();
        canvas.wipe();
        lamps.iter().for_each(|l| canvas.light(*l));
        app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(16));
        app.update();
        let mut q = app.world_mut().query::<(&PointLight, &Visibility)>();
        q.iter(app.world()).filter(|(_, v)| **v != Visibility::Hidden).map(|(l, _)| l.intensity).sum::<f32>()
    };
    let mut last = 0.0;
    for _ in 0..12 {
        let now = frame(&mut app, &[lamp(7, 0.0, false)]);
        assert!(now >= last, "it comes up without a flash");
        last = now;
    }
    assert_eq!(last, 1.0e6);
    let fading = frame(&mut app, &[]);
    assert!(fading > 0.0 && fading < last, "and goes out without a cut");
    for _ in 0..16 {
        frame(&mut app, &[]);
    }
    assert_eq!(frame(&mut app, &[]), 0.0);
}

/// While other lights still fade, the lamp that is free goes to the flare and not to a jet.
#[test]
fn a_free_lamp_goes_to_the_light_needed_most() {
    let mut app = App::new();
    app.init_resource::<FxCanvas>().init_resource::<Time>().add_systems(Update, show_canvas_lights);
    app.world_mut().spawn((PointLight::default(), Transform::default(), Visibility::Hidden, CanvasLight::default()));
    let mut canvas = app.world_mut().resource_mut::<FxCanvas>();
    [lamp(1, 0.0, false), lamp(2, 5.0, false), lamp(3, 60.0, true)].iter().for_each(|l| canvas.light(*l));
    app.world_mut().resource_mut::<Time>().advance_by(std::time::Duration::from_millis(16));
    app.update();
    let lit = app.world_mut().query::<&CanvasLight>().single(app.world()).unwrap().key;
    assert_eq!(lit, Some(3));
}

/// Without the game installed each sheet has a stand-in that fades out before its edges.
#[test]
fn every_sheet_has_a_stand_in() {
    for sheet in Sheet::ALL {
        let (texels, w, h, _, retail) = sheet.decode(None);
        assert!(!retail);
        assert_eq!(texels.len(), (w * h * 4) as usize);
        let cover = |x: u32, y: u32| texels[((y * w + x) * 4 + 3) as usize];
        assert!((0..w).any(|x| cover(x, h / 2) > 100), "{sheet:?} shows something");
        assert!((0..w).all(|x| cover(x, 0) < 40 && cover(x, h - 1) < 40), "{sheet:?}: no hard edge");
        for px in texels.as_chunks::<4>().0 {
            // sRGB bytes of a premultiplied colour never pass those of its coverage.
            let most = Srgba::from(LinearRgba::rgb(f32::from(px[3]) / 255.0 + 0.004, 0.0, 0.0)).to_u8_array()[0];
            assert!(px[0] <= most.saturating_add(1), "{sheet:?}: {px:?}");
        }
    }
}

#[test]
fn live_every_retail_sheet_is_found_and_cut_into_its_frames() {
    let Some(vfs) = poz2_vfs::discover_coh2_install(None).ok().and_then(|d| poz2_vfs::Vfs::mount(&d, "english").ok()) else {
        return;
    };
    for sheet in Sheet::ALL {
        let (texels, w, h, layout, retail) = sheet.decode(Some(&vfs));
        assert_eq!(retail, sheet.retail().is_some(), "{sheet:?}");
        assert_eq!(texels.len(), (w * h * 4) as usize);
        let most = texels.iter().skip(3).step_by(4).max();
        assert!(most > Some(&80), "{sheet:?} shows something: {most:?}");
        assert_eq!(layout.is_flipbook(), sheet == Sheet::Billow, "{sheet:?}: {layout:?}");
        let cut = matches!(sheet, Sheet::Billow | Sheet::Lick);
        assert_eq!(layout.cols * layout.rows > 1, cut, "{sheet:?}: {layout:?}");
    }
}
