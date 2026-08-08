use ratatui::layout::Rect;
use zen_agent_tui_app::app::OverlayKind;
use zen_agent_tui_app::layout::{ChatLayout, ChatLayoutMode, LayoutContext};

fn area(width: u16, height: u16) -> Rect {
    Rect::new(0, 0, width, height)
}

fn contains(outer: Rect, inner: Rect) -> bool {
    inner.x >= outer.x
        && inner.y >= outer.y
        && inner.right() <= outer.right()
        && inner.bottom() <= outer.bottom()
}

fn overlaps(left: Rect, right: Rect) -> bool {
    left.width > 0
        && left.height > 0
        && right.width > 0
        && right.height > 0
        && left.x < right.right()
        && right.x < left.right()
        && left.y < right.bottom()
        && right.y < left.bottom()
}

fn assert_disjoint(rects: &[Option<Rect>]) {
    let rects = rects.iter().flatten().copied().collect::<Vec<_>>();
    for (index, left) in rects.iter().enumerate() {
        for right in &rects[index + 1..] {
            assert!(!overlaps(*left, *right), "{left:?} overlaps {right:?}");
        }
    }
}

#[test]
fn breakpoint_examples_select_the_frozen_panel_sets() {
    let wide = ChatLayout::compute(area(140, 30), &LayoutContext::default());
    assert_eq!(wide.mode, ChatLayoutMode::Wide);
    assert!(wide.header.is_some());
    assert!(wide.sessions.is_some());
    assert!(wide.conversation.is_some());
    assert!(wide.context.is_some());
    assert!(wide.composer.is_some());
    assert!(wide.status_bar.is_some());

    let medium = ChatLayout::compute(area(100, 30), &LayoutContext::default());
    assert_eq!(medium.mode, ChatLayoutMode::Medium);
    assert!(medium.header.is_some());
    assert!(medium.sessions.is_none());
    assert!(medium.conversation.is_some());
    assert!(medium.context.is_none());
    assert!(medium.composer.is_some());

    let compact = ChatLayout::compute(area(79, 20), &LayoutContext::default());
    assert_eq!(compact.mode, ChatLayoutMode::Compact);
    assert!(compact.sessions.is_none());
    assert!(compact.conversation.is_some());
    assert!(compact.context.is_none());
    assert!(compact.composer.is_some());
}

#[test]
fn low_height_geometry_omits_detail_without_losing_width_mode() {
    for (width, mode) in [
        (140, ChatLayoutMode::Wide),
        (100, ChatLayoutMode::Medium),
        (79, ChatLayoutMode::Compact),
    ] {
        for height in 12..=19 {
            let layout = ChatLayout::compute(area(width, height), &LayoutContext::default());
            assert_eq!(layout.mode, mode);
            assert!(layout.header.is_none());
            assert_eq!(layout.composer.expect("composer").height, 3);
            assert_eq!(layout.status_bar.expect("status").height, 1);
        }
    }

    for width in [1, 79, 80, 119, 120, 300] {
        for height in 1..12 {
            let layout = ChatLayout::compute(area(width, height), &LayoutContext::default());
            assert_eq!(layout.mode, ChatLayoutMode::Short);
            assert!(layout.header.is_none());
            assert!(layout.sessions.is_none());
            assert!(layout.context.is_none());
        }
    }
}

#[test]
fn drawers_and_centered_overlays_preserve_base_chat_geometry() {
    for width in [100, 79] {
        let base = ChatLayout::compute(area(width, 30), &LayoutContext::default());

        let sessions = ChatLayout::compute(
            area(width, 30),
            &LayoutContext {
                overlay: Some(OverlayKind::Sessions),
            },
        );
        assert!(sessions.sessions.is_some());
        assert_eq!(sessions.conversation, base.conversation);
        assert_eq!(sessions.composer, base.composer);
        assert!(sessions.context.is_none());
        assert!(sessions.overlay.is_none());

        let context = ChatLayout::compute(
            area(width, 30),
            &LayoutContext {
                overlay: Some(OverlayKind::Context),
            },
        );
        assert!(context.context.is_some());
        assert_eq!(context.conversation, base.conversation);
        assert_eq!(context.composer, base.composer);
        assert!(context.sessions.is_none());
        assert!(context.overlay.is_none());

        if width < 80 {
            assert_eq!(sessions.sessions, sessions.conversation);
            assert_eq!(context.context, context.conversation);
        }

        for overlay in [OverlayKind::Command, OverlayKind::Help] {
            let layered = ChatLayout::compute(
                area(width, 30),
                &LayoutContext {
                    overlay: Some(overlay),
                },
            );
            assert_eq!(layered.conversation, base.conversation);
            assert_eq!(layered.composer, base.composer);
            assert!(layered.overlay.is_some());
        }
    }
}

#[test]
fn empty_dimensions_never_fabricate_a_panel() {
    for area in [area(0, 0), area(0, 30), area(140, 0)] {
        for overlay in [
            None,
            Some(OverlayKind::Command),
            Some(OverlayKind::Help),
            Some(OverlayKind::Sessions),
            Some(OverlayKind::Context),
        ] {
            let layout = ChatLayout::compute(area, &LayoutContext { overlay });
            assert_eq!(layout.rects().count(), 0);
        }
    }
}

#[test]
fn every_layout_rect_is_total_contained_and_non_overflowing() {
    let overlays = [
        None,
        Some(OverlayKind::Command),
        Some(OverlayKind::Help),
        Some(OverlayKind::Sessions),
        Some(OverlayKind::Context),
    ];

    for width in 0..=300 {
        for height in 0..=300 {
            let outer = area(width, height);
            for overlay in overlays {
                let layout = ChatLayout::compute(outer, &LayoutContext { overlay });

                for rect in layout.rects() {
                    assert!(contains(outer, rect), "{rect:?} escaped {outer:?}");
                    assert!(u32::from(rect.x) + u32::from(rect.width) <= u32::from(u16::MAX));
                    assert!(u32::from(rect.y) + u32::from(rect.height) <= u32::from(u16::MAX));
                }

                let mut base = vec![
                    layout.header,
                    layout.conversation,
                    layout.composer,
                    layout.status_bar,
                ];
                if layout.mode == ChatLayoutMode::Wide {
                    base.push(layout.sessions);
                    base.push(layout.context);
                }
                assert_disjoint(&base);

                if outer.width > 0
                    && outer.height > 0
                    && !matches!(layout.mode, ChatLayoutMode::Wide | ChatLayoutMode::Short)
                {
                    if overlay == Some(OverlayKind::Sessions) {
                        assert!(layout.sessions.is_some());
                    }
                    if overlay == Some(OverlayKind::Context) {
                        assert!(layout.context.is_some());
                    }
                }
            }
        }
    }
}
