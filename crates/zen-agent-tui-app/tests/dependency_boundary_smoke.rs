use std::fs;
use std::path::Path;

#[test]
fn product_manifest_uses_only_approved_tui_dependencies() {
    let manifest_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
    let manifest = fs::read_to_string(&manifest_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", manifest_path.display()));
    let (normal_manifest, dev_dependencies) = manifest
        .split_once("[dev-dependencies]")
        .expect("manifest must separate dev-only dependencies");
    let dependencies = normal_manifest
        .split_once("[dependencies]")
        .map(|(_, remainder)| remainder)
        .expect("manifest must contain a normal [dependencies] section");

    for required in [
        "anyhow.workspace = true",
        "crossterm.workspace = true",
        "pulldown-cmark.workspace = true",
        "ratatui.workspace = true",
        "syntect.workspace = true",
        "zen-agent-client.workspace = true",
        "zen-agent-presentation.workspace = true",
    ] {
        assert!(
            dependencies.contains(required),
            "missing dependency {required}"
        );
    }

    let bounded_runtime_dependency =
        r#"tokio = { workspace = true, features = ["macros", "rt", "sync", "time"] }"#;
    assert!(
        dependencies.contains(bounded_runtime_dependency),
        "missing dependency {bounded_runtime_dependency}"
    );

    for forbidden in [
        "zen-agent-proto",
        "zen-agent-service",
        "zen-agent-app =",
        "zen-agent-adapters",
        "zen-agent-core",
        "zen-agent-cli =",
        "zen-agent-tui =",
        "tonic",
    ] {
        assert!(
            !dependencies.contains(forbidden),
            "normal dependencies contain forbidden dependency {forbidden}"
        );
    }

    for dev_only in [
        "tokio-stream.workspace = true",
        "tonic.workspace = true",
        "zen-agent-proto = { path = \"../zen-agent-proto\" }",
    ] {
        assert!(
            dev_dependencies.contains(dev_only),
            "missing dev-only dependency {dev_only}"
        );
        assert!(
            !normal_manifest.contains(dev_only),
            "dev-only dependency leaked into normal manifest: {dev_only}"
        );
    }
}

#[test]
fn virtual_scrollback_keeps_safe_projection_and_visible_only_boundaries() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let scrollback_source = [
        "src/scrollback/mod.rs",
        "src/scrollback/store.rs",
        "src/scrollback/height_cache.rs",
        "src/scrollback/prefix_index.rs",
        "src/scrollback/viewport.rs",
    ]
    .into_iter()
    .map(|relative| {
        let path = crate_root.join(relative);
        fs::read_to_string(&path)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
    })
    .collect::<Vec<_>>()
    .join("\n");
    let conversation_path = crate_root.join("src/widgets/conversation.rs");
    let conversation_source = fs::read_to_string(&conversation_path)
        .unwrap_or_else(|error| panic!("failed to read {}: {error}", conversation_path.display()));

    for forbidden in [
        "zen_agent_proto",
        "zen_agent_service",
        "zen_agent_app",
        "payload_json",
        "latest_provider_error_message",
        "tool_result_legacy",
        "raw_tool_result",
    ] {
        assert!(
            !scrollback_source.contains(forbidden),
            "forbidden {forbidden}"
        );
    }
    assert!(!conversation_source.contains("CONVERSATION_BLOCK_CAPACITY"));
    assert!(!conversation_source.contains("older_preview_blocks_omitted"));
    assert!(conversation_source.contains("visible.paint_segments"));
    assert!(!conversation_source.contains("for block in scrollback.store.blocks()"));
    assert!(!conversation_source.contains("for segment in scrollback.store.segments()"));
}

#[test]
fn semantic_renderer_stays_typed_visible_only_and_single_layout_source() {
    let crate_root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let read_tree = |relative: &str| {
        let root = crate_root.join(relative);
        fs::read_dir(&root)
            .unwrap_or_else(|error| panic!("failed to read {}: {error}", root.display()))
            .map(|entry| {
                let path = entry.expect("directory entry").path();
                fs::read_to_string(&path)
                    .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
            })
            .collect::<Vec<_>>()
            .join("\n")
    };
    let render = read_tree("src/render");
    let theme = read_tree("src/theme");
    let widget = fs::read_to_string(crate_root.join("src/widgets/conversation.rs"))
        .expect("conversation widget source");
    for forbidden in [
        "payload_json",
        "zen_agent_proto",
        "zen_agent_service",
        "zen_agent_app",
        "latest_provider_error_message",
        "tool_result_legacy",
        "std::process::Command",
    ] {
        assert!(!render.contains(forbidden), "render contains {forbidden}");
        assert!(!theme.contains(forbidden), "theme contains {forbidden}");
    }
    assert!(widget.contains("visible.paint_segments"));
    assert!(widget.contains("layout_segment"));
    assert!(widget.contains("paint_row"));
    assert!(render.contains("MarkdownStreamState"));
    assert!(render.contains("layout_markdown_segment"));
    assert!(render.contains("layout_diff_fence_segment"));
    assert!(!widget.contains("layout_basic_text"));
    assert!(!widget.contains("store.blocks().iter()"));
    assert!(!widget.contains("store.segments().iter()"));
}

#[test]
fn dependency_scan_rejects_widget_client_and_raw_payload_access() {
    let widget_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/widgets");
    let widget_source = fs::read_dir(&widget_root)
        .expect("widget directory")
        .map(|entry| {
            let path = entry.expect("widget entry").path();
            fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
        })
        .collect::<Vec<_>>()
        .join("\n");

    for forbidden in [
        "zen_agent_client",
        "zen_agent_proto",
        "payload_json",
        "approval_correlation",
        "respond_approval",
    ] {
        assert!(
            !widget_source.contains(forbidden),
            "widget source contains forbidden dependency {forbidden}"
        );
    }
}

#[test]
fn work_views_stay_render_only_and_do_not_reintroduce_legacy_runtime_dependencies() {
    let views_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src/views");
    let views_source = fs::read_dir(&views_root)
        .expect("views directory")
        .map(|entry| {
            let path = entry.expect("view entry").path();
            fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("failed to read {}: {error}", path.display()))
        })
        .collect::<Vec<_>>()
        .join("\n");

    for forbidden in [
        "zen_agent_client",
        "zen_agent_proto",
        "zen_agent_service",
        "zen_agent_app",
        "zen_agent_adapters",
        "zen_agent_tui",
        "dashboard::",
        "event::poll",
        "Terminal::new",
        "EnterAlternateScreen",
    ] {
        assert!(
            !views_source.contains(forbidden),
            "work-view source contains forbidden dependency {forbidden}"
        );
    }
}
