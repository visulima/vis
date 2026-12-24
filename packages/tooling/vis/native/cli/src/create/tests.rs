use super::*;

fn words(list: &[&str]) -> Vec<String> {
    std::iter::once("create").chain(list.iter().copied()).map(str::to_owned).collect()
}

fn scaffold_of(list: &[&str]) -> Option<(Builtin, String, String, bool)> {
    match parse(&words(list)) {
        Ok(Request::Scaffold { builtin, template, name, agent }) => Some((builtin, template, name, agent)),
        _ => None,
    }
}

#[test]
fn the_listing_and_the_scaffolds_are_the_shapes_it_answers() {
    assert_eq!(parse(&words(&["--list"])), Ok(Request::List));
    assert_eq!(
        scaffold_of(&["vis:library", "my-lib"]),
        Some((Builtin::Library, "vis:library".to_owned(), "my-lib".to_owned(), true))
    );
    assert_eq!(scaffold_of(&["vis:lib"]), Some((Builtin::Library, "vis:lib".to_owned(), "lib".to_owned(), true)));
    assert_eq!(
        scaffold_of(&["--no-agent", "vis:monorepo", "ws2", "--no-interactive"]),
        Some((Builtin::Monorepo, "vis:monorepo".to_owned(), "ws2".to_owned(), false))
    );
    assert_eq!(
        scaffold_of(&["vis:generator"]),
        Some((Builtin::Generator, "vis:generator".to_owned(), "generator".to_owned(), true))
    );
}

#[test]
fn every_other_shape_is_nodes() {
    for shape in [
        // No template: Node prompts or fails.
        &[][..],
        &["--no-agent"],
        // `--list` is the whole run.
        &["--list", "vis:library"],
        &["--list", "--no-agent"],
        &["--list", "--list"],
        &["--list=true"],
        // Templates that run `dlx`, a registry, or a download; spellings Node lower-cases.
        &["vis:app", "x"],
        &["vis:application"],
        &["vis:LIBRARY", "x"],
        &["vite", "x"],
        &["user/repo"],
        &["@org"],
        // Flags that are not read.
        &["vis:library", "x", "--editor", "vscode"],
        &["vis:library", "x", "--git-init"],
        &["vis:library", "x", "--interactive"],
        &["vis:library", "x", "--cwd", "."],
        &["vis:library", "x", "--quiet"],
        &["vis:library", "x", "--dry-run"],
        &["vis:library", "x", "--agent", "--no-agent"],
        &["vis:library", "x", "--no-agent", "--no-agent"],
        &["vis:library", "x", "--agent=false"],
        &["vis:library", "x", "--"],
        &["vis:library", "--", "x"],
        &["vis:library", "x", "--", "--template", "y"],
        // Names the handler changes or refuses.
        &["vis:library", ""],
        &["vis:library", "My-Lib"],
        &["vis:library", "my_lib"],
        &["vis:library", "-x"],
        &["vis:library", "1lib"],
        &["vis:library", "a--b"],
        &["vis:library", "a-"],
        &["vis:library", "a/b"],
        &["vis:library", "../x"],
        &["vis:library", "."],
        &["vis:library", "fs"],
        &["vis:library", "http"],
        &["vis:library", "test"],
        &["vis:library", "on"],
        &["vis:library", "x", "y"],
    ] {
        assert!(parse(&words(shape)).is_err(), "{shape:?}");
    }
}

#[test]
fn a_name_is_a_plain_lowercase_word() {
    for name in ["a", "my-lib", "lib2", "a-b-c", "x1-y2"] {
        assert!(plain_name(name), "{name}");
    }

    for name in ["", "A", "-a", "a-", "a--b", "1a", "a_b", "a.b", "a b", "é", "fs", "util", "true", "n", "test"] {
        assert!(!plain_name(name), "{name:?}");
    }

    assert!(!plain_name(&"a".repeat(61)));
    assert!(plain_name(&"a".repeat(60)));
}

fn object(text: &str) -> Map<String, Value> {
    serde_json::from_str(text).expect("a JSON object")
}

#[test]
fn only_install_and_an_empty_alias_table_are_read_from_the_create_block() {
    assert_eq!(create_settings(&object("{}")), Some(Settings { install_off: false }));
    assert_eq!(create_settings(&object(r#"{"install":false}"#)), Some(Settings { install_off: true }));
    assert_eq!(create_settings(&object(r#"{"install":true,"templates":{}}"#)), Some(Settings { install_off: false }));

    for other in [
        r#"{"install":"no"}"#,
        r#"{"install":0}"#,
        r#"{"templates":{"a":"b"}}"#,
        r#"{"templates":[]}"#,
        r#"{"defaultEditor":"vscode"}"#,
        r#"{"defaultTemplate":"vis:library"}"#,
        r#"{"gitInit":true}"#,
        r#"{"preferOffline":true}"#,
        r#"{"install":false,"auth":"x"}"#,
    ] {
        assert_eq!(create_settings(&object(other)), None, "{other}");
    }
}

fn scratch(name: &str) -> PathBuf {
    let path = env::temp_dir().join(format!("vis-create-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&path);

    fs::create_dir_all(&path).expect("create the scratch directory");

    path
}

#[test]
fn the_shallowest_missing_directory_is_what_a_failed_write_removes() {
    let root = scratch("missing");

    // `packages` does not exist yet: it is created too.
    assert_eq!(first_missing(&root.join("packages").join("a"), &root), Some(root.join("packages")));

    fs::create_dir_all(root.join("packages")).expect("create packages");

    assert_eq!(first_missing(&root.join("packages").join("a"), &root), Some(root.join("packages").join("a")));
    assert_eq!(first_missing(&root.join("a"), &root), Some(root.join("a")));

    // The target is there, as a file, a directory, or a link: Node's.
    fs::create_dir_all(root.join("packages").join("dir")).expect("create dir");
    fs::write(root.join("packages").join("file"), "x").expect("create file");
    std::os::unix::fs::symlink("dir", root.join("packages").join("link")).expect("create link");

    for existing in ["dir", "file", "link"] {
        assert_eq!(first_missing(&root.join("packages").join(existing), &root), None, "{existing}");
    }

    // A link where a directory belongs.
    std::os::unix::fs::symlink("packages", root.join("alias")).expect("create alias");

    assert_eq!(first_missing(&root.join("alias").join("a"), &root), None);

    // A file where a directory belongs.
    assert_eq!(first_missing(&root.join("packages").join("file").join("a"), &root), None);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_plan_names_the_lines_the_handler_prints() {
    let root = scratch("plan");
    let plan = scaffold(
        Request::Scaffold {
            builtin: Builtin::Generator,
            template: "vis:generator".to_owned(),
            name: "gen".to_owned(),
            agent: true,
        },
        &root,
    )
    .expect("a plan");
    let target = root.join("packages").join("gen");
    let shown = target.to_str().expect("text");
    let lines: Vec<String> = plan.messages.iter().map(|(_, text)| text.clone()).collect();

    assert_eq!(plan.target, target);
    assert_eq!(plan.first_missing, root.join("packages"));
    assert_eq!(
        lines,
        [
            "Template: vis:generator".to_owned(),
            "Project:  gen".to_owned(),
            format!("Target:   {shown}"),
            "Scaffolding code generator...".to_owned(),
            "Created package.json".to_owned(),
            "Created bin/index.js (executable)".to_owned(),
            "Created tsconfig.json".to_owned(),
            "Created src/index.ts".to_owned(),
            "Created .ai/instructions".to_owned(),
            "Project created successfully!".to_owned(),
            "Next steps:".to_owned(),
            format!("  cd {shown}"),
            "  pnpm install".to_owned(),
            "  pnpm run dev".to_owned(),
        ]
    );

    // A newline on stderr after the target, around the success line, and after the steps.
    let breaks: Vec<usize> =
        plan.stderr_breaks.iter().copied().enumerate().filter(|(_, count)| *count > 0).map(|(at, _)| at).collect();

    assert_eq!(breaks, [3, 9, 10, 14]);

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_scaffold_writes_the_files_with_the_modes_node_leaves() {
    let root = scratch("write");
    let plan = scaffold(
        Request::Scaffold {
            builtin: Builtin::Generator,
            template: "vis:generator".to_owned(),
            name: "gen".to_owned(),
            agent: true,
        },
        &root,
    )
    .expect("a plan");

    write(&plan, &mut Created::default()).expect("the files are written");

    let mode = |path: &str| fs::metadata(plan.target.join(path)).expect("a file").permissions().mode() & 0o777;

    assert_eq!(mode("bin/index.js"), 0o755);
    assert_ne!(mode("package.json") & 0o111, 0o111);
    assert!(fs::read_to_string(plan.target.join("package.json")).expect("text").contains("\"name\": \"gen\""));
    assert_eq!(fs::read_to_string(plan.target.join(".ai/instructions")).expect("text"), AGENT_INSTRUCTIONS);

    // A second run into the same target is refused before anything is written.
    assert!(first_missing(&plan.target, &root).is_none());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_target_that_appears_meanwhile_is_left_alone() {
    let root = scratch("rollback");
    let plan = scaffold(
        Request::Scaffold {
            builtin: Builtin::Library,
            template: "vis:library".to_owned(),
            name: "lib".to_owned(),
            agent: true,
        },
        &root,
    )
    .expect("a plan");

    // Another process made the target after the plan was worked out.
    fs::create_dir_all(plan.target.join("src")).expect("create the other run's directory");
    fs::write(plan.target.join("src").join("mine.ts"), "x").expect("create the other run's file");

    let mut created = Created::default();

    assert!(write(&plan, &mut created).is_err());

    created.undo();

    assert_eq!(fs::read_to_string(plan.target.join("src").join("mine.ts")).expect("still there"), "x");

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn undoing_removes_what_the_run_created_and_nothing_else() {
    let root = scratch("undo");
    let mut created = Created::default();

    created.directory(&root.join("a")).expect("create a");
    created.file(&root.join("a").join("one"), "1", false).expect("create one");
    created.directory(&root.join("a").join("b")).expect("create b");
    fs::write(root.join("a").join("b").join("foreign"), "x").expect("a file of another run");
    created.undo();

    // The directory that holds a foreign file stays, and so does what is above it.
    assert!(root.join("a").join("b").join("foreign").exists());
    assert!(!root.join("a").join("one").exists());

    // A directory that exists is never taken over.
    assert!(Created::default().directory(&root.join("a")).is_err());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn a_manifest_is_loadable_when_it_is_absent_or_an_object_with_text_for_name_and_type() {
    let root = scratch("manifest");

    assert!(package_is_loadable(&root));

    for (text, loadable) in [
        ("{}", true),
        (r#"{"name":"r","type":"module","private":true}"#, true),
        (r#"{"name":5}"#, false),
        (r#"{"type":5}"#, false),
        ("[]", false),
        ("null", false),
        (r#""s""#, false),
        ("", false),
        (r#"{"name":"r",}"#, false),
    ] {
        fs::write(root.join("package.json"), text).expect("write the manifest");

        assert_eq!(package_is_loadable(&root), loadable, "{text:?}");
    }

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn the_listing_is_what_the_handler_prints() {
    let layout = Layout { width: 80, colour: false };
    let messages: Vec<(Level, String)> = LISTING.iter().map(|line| (Level::Info, (*line).to_owned())).collect();
    let output = render(layout, &messages, &[]).expect("plain text");

    assert!(output.stderr.is_empty());
    assert!(output.stdout.contains("  Built-in templates:"));
    assert!(output.stdout.contains("    vis:generator    Code generator scaffold with bin entry"));
    assert_eq!(output.stdout.matches(" INFO ").count(), LISTING.len());
}
