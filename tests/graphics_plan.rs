//! Exercise the public inspection path, including real parser and stdlib imports.
use std::process::Command;

const PAINT: &str = include_str!("../examples/gpu/graphics/paint.abv");
const LIGHT: &str = include_str!("../examples/gpu/graphics/lighting.abv");
const BASIC: &str = "--entry paint --vertex clip,tint";
const LIT: &str = "--entry shade --vertex position,normal --instance model --draw projection,light";

fn inspect(source: &str, options: &str) -> Result<String, String> {
    let file = tempfile::Builder::new()
        .suffix(".abv")
        .tempfile()
        .expect("fixture");
    std::fs::write(file.path(), source).expect("source");
    let result = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["explain", "graphics"])
        .arg(file.path())
        .args(options.split_whitespace())
        .output()
        .expect("run brievc");
    if !result.status.success() {
        assert!(result.stdout.is_empty(), "partial plan on error");
        return Err(String::from_utf8_lossy(&result.stderr).into_owned());
    }
    Ok(String::from_utf8_lossy(&result.stdout).into_owned())
}

fn rejects(source: &str, options: &str, reason: &str) {
    let error = inspect(source, options).expect_err("invalid plan accepted");
    assert!(error.contains(reason), "expected {reason}, got {error}");
}

#[test]
fn actual_binding_changes_frequency_without_changing_source() {
    let a = inspect(PAINT, BASIC).expect("vertex tint");
    assert!(a.contains("vertex input tint"));
    let b = inspect(PAINT, "--entry paint --draw tint --vertex clip").expect("shared tint");
    assert!(b.contains("draw input tint"));
    assert!(b.contains("raster perspective / centre"));
    assert_eq!(
        a,
        inspect(PAINT, "--vertex tint,clip --entry paint").expect("reordered")
    );
}

#[test]
fn rates_must_cover_parameters_exactly_once() {
    rejects(PAINT, "--entry paint --vertex clip", "missing binding");
    rejects(
        PAINT,
        "--entry paint --vertex clip,tint --draw tint",
        "duplicate binding",
    );
    rejects(
        PAINT,
        "--entry paint --vertex clip,tint,extra",
        "unknown binding",
    );
    rejects(PAINT, "--vertex clip,tint", "--entry");
}

#[test]
fn lighting_preserves_the_authored_order() {
    let result = inspect(LIGHT, LIT).expect("lighting");
    for step in [
        "instance * %3 %2",
        "vertex * %5 %0",
        "fragment raster perspective / centre %6 %1",
        "fragment normalize %7",
        "fragment dot %8 %4",
        "fragment max %9 %10",
    ] {
        assert!(result.contains(step), "{step} missing from {result}");
    }
    let gouraud = LIGHT
        .replace("raster(clip, normal)", "normalize(normal)")
        .replace(
            "term max(dot(normalize(surface), light), 0.0);",
            "term raster(clip, max(dot(surface, light), 0.0));",
        );
    let result = inspect(&gouraud, LIT).expect("vertex lighting");
    assert!(result.contains("vertex normalize") && result.contains("vertex dot"));
    assert!(!result.contains("fragment normalize"));
}

#[test]
fn imports_and_helpers_resolve_by_identity() {
    let alias = PAINT
        .replace("{ raster }", "{ crossSurface: raster }")
        .replace("term raster(", "term crossSurface(")
        .replace("Vector", "Vec")
        .replace("{ Vec }", "{ Vec: Vector }");
    let helper = format!("{alias}\ndefn raster(a: Vec<Float32, 4>) {{ term a; }};");
    let plan = inspect(
        &helper.replace("clip, tint);", "clip, raster(tint));"),
        BASIC,
    )
    .expect("alias");
    assert_eq!(plan, inspect(PAINT, BASIC).expect("original"));
    let unrelated = PAINT.replace(
        "import { raster } from \"std/graphics.bv\";",
        "defn raster(a: Vector<Float32,4>, b: Vector<Float32,4>) { term b; };",
    );
    rejects(&unrelated, BASIC, "G042");
}

#[test]
fn interpolation_is_typed_and_propagates_through_helpers() {
    let source = PAINT.replace("{ raster }", "{ raster, linear, centroid, flat }");
    let helper =
        format!("{source}\ndefn transfer(x: Vector<Float32,4>) {{ term centroid(linear(x)); }};");
    let result = inspect(
        &helper.replace("clip, tint);", "clip, transfer(tint));"),
        BASIC,
    )
    .expect("qualifiers");
    assert!(result.contains("linear / centroid"));
    let integer = source.replace("tint: Vector<Float32, 4>", "tint: Int");
    assert!(
        inspect(&integer, BASIC)
            .expect("integer")
            .contains("flat / first")
    );
    rejects(
        &integer.replace("clip, tint);", "clip, linear(tint));"),
        BASIC,
        "integer payload",
    );
    rejects(
        &source.replace("clip, tint);", "clip, centroid(flat(tint)));"),
        BASIC,
        "centroid",
    );
    rejects(
        &source.replace("clip, tint);", "clip, linear(flat(tint)));"),
        BASIC,
        "contradictory",
    );
}

#[test]
fn crossings_are_coherent_and_one_way() {
    let change = |expr: &str| PAINT.replace("raster(clip, tint)", expr);
    rejects(&change("raster(clip, tint) + tint"), BASIC, "G042");
    rejects(
        &change("raster(raster(clip, tint), tint)"),
        BASIC,
        "fragment result",
    );
    rejects(
        &change("raster(clip, tint) + raster(tint, clip)"),
        BASIC,
        "incompatible clip",
    );
    inspect(&change("raster(clip, tint) + raster(clip, clip)"), BASIC).expect("shared clip");
    rejects(&change("tint"), BASIC, "G042");
    rejects(
        &change("tint"),
        "--entry paint --vertex clip --draw tint",
        "no live raster",
    );
}

#[test]
fn shape_and_effect_errors_fail_closed() {
    rejects(
        &LIGHT.replace(
            "model: Matrix<Float32, 4, 4>",
            "model: Matrix<Float32, 3, 4>",
        ),
        LIT,
        "incompatible graphics operands",
    );
    rejects(
        &LIGHT.replace("light: Vector<Float32, 3>", "light: Vector<Float32, 4>"),
        LIT,
        "arguments to dot",
    );
    rejects(
        &PAINT.replace("clip: Vector<Float32, 4>", "clip: Vector<Float32, 3>"),
        BASIC,
        "four-component",
    );
    rejects(
        &PAINT.replace("term raster", "tint = clip; term raster"),
        BASIC,
        "pure let",
    );
    rejects(
        &PAINT.replace("term raster", "term paint"),
        BASIC,
        "recursive",
    );
}

#[test]
fn check_accepts_the_unbound_module_but_rejects_bad_shapes() {
    for file in [
        "lib/std/graphics.bv",
        "examples/gpu/graphics/paint.abv",
        "examples/gpu/graphics/lighting.abv",
        "examples/gpu/graphics/surface.abv",
    ] {
        let checked = Command::new(env!("CARGO_BIN_EXE_brievc"))
            .args(["check", file])
            .output()
            .expect("check");
        assert!(
            checked.status.success(),
            "{}",
            String::from_utf8_lossy(&checked.stderr)
        );
    }
    let file = tempfile::Builder::new()
        .suffix(".abv")
        .tempfile()
        .expect("file");
    std::fs::write(
        file.path(),
        LIGHT.replace(
            "position: Vector<Float32, 4>",
            "position: Vector<Float32, 2>",
        ),
    )
    .expect("write fixture");
    let checked = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .arg("check")
        .arg(file.path())
        .output()
        .expect("check");
    assert!(!checked.status.success());
    assert!(String::from_utf8_lossy(&checked.stderr).contains("incompatible graphics operands"));
}

const SURFACE: &str = include_str!("../examples/gpu/graphics/surface.abv");
const SURFACE_ARGS: &str = "--entry shade --vertex clip,s --draw light --target webgl2";

#[test]
fn nested_record_fields_keep_sampling_and_only_live_resources() {
    let plan = inspect(SURFACE, SURFACE_ARGS).expect("structured interface");
    assert!(plan.contains("interface webgl2 triangle"));
    assert!(plan.contains("varying 0 payload.material.tint Vector<Float32,4> perspective / centre vertex %2 -> fragment %5"));
    assert!(plan.contains(
        "varying 1 payload.normal Vector<Float32,3> perspective / centroid vertex %1 -> fragment %7"
    ));
    assert_eq!(plan.matches("attribute ").count(), 3);
    assert!(!plan.contains("unused"));
    assert_eq!(
        plan,
        inspect(
            SURFACE,
            "--vertex s,clip --entry shade --target webgl2 --draw light"
        )
        .expect("reordered")
    );
}

#[test]
fn record_errors_are_local_and_bounded() {
    rejects(
        &SURFACE.replace(", material: s.material", ""),
        SURFACE_ARGS,
        "missing field Surface.material",
    );
    rejects(
        &SURFACE.replace("f.material.tint", "f.material.unknown"),
        SURFACE_ARGS,
        "unknown field Material.unknown",
    );
    rejects(
        &SURFACE.replace("unused: Int", "unused: Material"),
        SURFACE_ARGS,
        "recursive",
    );
    rejects(
        &SURFACE.replace("material: s.material", "material: s.normal"),
        SURFACE_ARGS,
        "Surface.material",
    );
    rejects(
        &SURFACE.replace("unused: Int", "tint: Int"),
        SURFACE_ARGS,
        "duplicate field",
    );
}

#[test]
fn profile_checks_only_live_transfers_and_never_approximates() {
    for (mode, why) in [
        ("linear", "screen-linear"),
        ("flat", "first logical vertex"),
    ] {
        let source = PAINT
            .replace("{ raster }", &format!("{{ raster, {mode} }}"))
            .replace("clip, tint);", &format!("clip, {mode}(tint));"));
        assert!(inspect(&source, BASIC).expect("logical").contains(mode));
        rejects(&source, &format!("{BASIC} --target webgl2"), why);
    }
    rejects(
        PAINT,
        &format!("{BASIC} --target cuda"),
        "unsupported graphics target",
    );
}

#[test]
fn interface_distinguishes_rate_from_stage_use() {
    let plan = inspect(LIGHT, &format!("{LIT} --target webgl2")).expect("lighting");
    assert!(plan.contains("attribute 2 columns 4 divisor 1 = %2"));
    assert!(plan.contains("uniform 0 = %3 vertex\n"));
    assert!(plan.contains("uniform 1 = %4 fragment\n"));
    let both = PAINT.replace("raster(clip, tint)", "raster(clip + tint, clip) + tint");
    let plan = inspect(&both, "--entry paint --vertex clip --draw tint").expect("both stages");
    assert!(plan.contains("uniform 0 = %1 vertex+fragment"));
}

#[test]
fn matrix_columns_reserve_locations_and_obey_profile_limit() {
    let source = LIGHT.replace(
        "projection * model * position",
        "projection * model * model * position",
    );
    let args = "--entry shade --vertex position,normal --instance model,projection --draw light --target webgl2";
    assert!(
        inspect(&source, args)
            .expect("two matrices")
            .contains("attribute 6 columns 4 divisor 1 = %3")
    );
    let many = source
        .replace(
            "light: Vector",
            "a: Matrix<Float32,4,4>, b: Matrix<Float32,4,4>, light: Vector",
        )
        .replace("projection * model", "a * b * projection * model");
    rejects(
        &many,
        &args.replace("model,projection", "model,projection,a,b"),
        "18/16 attribute",
    );
}

#[test]
fn varying_limit_counts_transfers_not_inputs() {
    let inputs = |n| {
        PAINT.replace(
            "raster(clip, tint)",
            &vec!["raster(clip, tint)"; n].join(" + "),
        )
    };
    let args = format!("{BASIC} --target webgl2");
    inspect(&inputs(15), &args).expect("portable slots");
    rejects(&inputs(16), &args, "16/15 varying");
}

fn build(dir: &std::path::Path, source: &str, options: &str) -> Result<[String; 3], String> {
    let path = dir.join("fixture.abv");
    std::fs::write(&path, source).expect("fixture");
    let out = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build", "--target", "webgl2"])
        .arg(&path)
        .arg("--out")
        .arg(dir)
        .args(options.split_whitespace())
        .output()
        .expect("brievc");
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).into_owned());
    }
    Ok(["vert.glsl", "frag.glsl", "bindings.json"].map(|suffix| {
        std::fs::read_to_string(dir.join(format!("fixture.{suffix}"))).expect("artifact")
    }))
}

#[test]
fn build_preserves_source_order_and_shared_interface() {
    let dir = tempfile::tempdir().expect("directory");
    let artifacts = build(dir.path(), LIGHT, LIT).expect("lighting");
    assert_eq!(
        artifacts,
        build(
            dir.path(),
            LIGHT,
            "--draw light,projection --instance model --vertex normal,position --entry shade"
        )
        .expect("rebuild")
    );
    let [vertex, fragment, bindings] = artifacts;
    assert!(vertex.contains("mat4x4 v5 = v3 * v2;"));
    assert!(vertex.contains("gl_Position = v6;"));
    assert!(!vertex.contains("normalize"));
    assert!(fragment.contains("normalize(v7)") && fragment.contains("max(v9, v10)"));
    let meta: serde_json::Value = serde_json::from_str(&bindings).expect("json");
    let model = &meta["attributes"][2];
    assert_eq!(model["columns"], 4);
    assert_eq!(model["location"], 2);
    assert_eq!(model["divisor"], 1);
    assert_eq!(model["strideBytes"], 64);
    assert_eq!(model["columnBytes"], 16);
    assert_eq!(meta["output"]["type"], "float");
    let index = fragment
        .lines()
        .position(|line| line.contains("normalize"))
        .expect("normalize")
        + 1;
    let offset = meta["sourceMap"]["firstLine"].as_u64().expect("line") as usize;
    assert_eq!(meta["sourceMap"]["fragment"][index - offset], 8);
}

#[test]
fn nested_centroid_matches_both_stages_and_dead_fields_are_omitted() {
    let dir = tempfile::tempdir().expect("directory");
    let [vertex, fragment, bindings] = build(
        dir.path(),
        SURFACE,
        "--entry shade --vertex clip,s --draw light",
    )
    .expect("surface");
    assert!(vertex.contains("centroid out highp vec3 v7;"));
    assert!(fragment.contains("centroid in highp vec3 v7;"));
    assert!(!bindings.contains("unused"));
    assert!(bindings.contains("s.material.tint"));
}

#[test]
fn rectangular_matrix_and_shared_parameters_use_glsl_dimensions() {
    let dir = tempfile::tempdir().expect("directory");
    let source = PAINT
        .replace("{ Vector }", "{ Vector, Matrix }")
        .replace(
            "clip: Vector<Float32, 4>",
            "clip: Vector<Float32, 3>, transform: Matrix<Float32, 4, 3>",
        )
        .replace(
            "raster(clip, tint)",
            "raster(transform * clip + tint, tint) + tint",
        );
    let [vertex, fragment, bindings] = build(
        dir.path(),
        &source,
        "--entry paint --vertex clip --instance transform --draw tint",
    )
    .expect("rectangular");
    assert!(vertex.contains("in highp mat3x4 v1;"));
    let desc = host(dir.path());
    let matrix = &desc["fields"][1];
    assert_eq!(matrix["type"], "Matrix<Float32,4,3>");
    assert_eq!(
        matrix["layout"],
        serde_json::json!({
            "rows":4, "columns":3, "columnBytes":16, "strideBytes":48, "order":"column-major"
        })
    );
    assert_eq!(desc["fields"][2]["stages"], "vertex+fragment");
    assert_eq!(
        desc["blake3"]["bindings"],
        blake3::hash(bindings.as_bytes()).to_hex().as_str()
    );
    assert!(
        vertex.contains("uniform highp vec4 v2;") && fragment.contains("uniform highp vec4 v2;")
    );
    assert!(bindings.contains("vertex+fragment"));
}

#[test]
fn rejected_build_preserves_existing_outputs() {
    let dir = tempfile::tempdir().expect("directory");
    let original = build(dir.path(), PAINT, BASIC).expect("paint");
    let linear = PAINT
        .replace("{ raster }", "{ raster, linear }")
        .replace("clip, tint);", "clip, linear(tint));");
    assert!(
        build(dir.path(), &linear, BASIC)
            .expect_err("no approximation")
            .contains("screen-linear")
    );
    assert!(build(dir.path(), PAINT, "--entry paint --vertex clip").is_err());
    for (i, suffix) in ["vert.glsl", "frag.glsl", "bindings.json"]
        .iter()
        .enumerate()
    {
        assert_eq!(
            std::fs::read_to_string(dir.path().join(format!("fixture.{suffix}")))
                .expect("previous"),
            original[i]
        );
    }
    let blocker = dir.path().join("fixture.bindings.json");
    std::fs::remove_file(&blocker).expect("remove test file");
    std::fs::create_dir(blocker).expect("block destination");
    assert!(build(dir.path(), LIGHT, LIT).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.path().join("fixture.vert.glsl")).expect("previous"),
        original[0]
    );
}

#[test]
fn webgl_rejects_compute_nodes_without_publishing_shaders() {
    let dir = tempfile::tempdir().expect("directory");
    let source = include_str!("../examples/gpu/vector_product/product.abv");
    let error = build(dir.path(), source, "--entry project").expect_err("compute dispatch");
    assert!(error.contains("pure defn"));
    assert!(!dir.path().join("fixture.vert.glsl").exists());
}

#[test]
fn spatial_operations_keep_shape_and_arity_through_webgl() {
    let source = include_str!("../examples/geometry/surface.abv");
    let options = "--entry surface --vertex clip,a --draw b";
    let dir = tempfile::tempdir().expect("directory");
    let [_, fragment, _] = build(dir.path(), source, options).expect("spatial operations");
    for name in ["cross", "normalize", "reflect", "length", "mix", "clamp"] {
        assert!(fragment.contains(&format!("= {name}(")), "{fragment}");
    }
    for (before, after, error) in [
        ("Float32, 3", "Float32, 2", "arguments to cross"),
        (
            "reflect(v, n)",
            "reflect(v, length(n))",
            "arguments to reflect",
        ),
        ("length(v)", "length(1.0)", "arguments to length"),
        ("length(v)", "v", "arguments to mix"),
        ("0.0, 1.0", "0.0, v", "arguments to clamp"),
    ] {
        rejects(&source.replace(before, after), options, error);
    }
}

const SHARED: &str = include_str!("../examples/geometry/shared.abv");
const SHARED_ARGS: &str = "--entry shade --vertex clip,normal --draw light";

#[test]
fn helpers_resolve_relative_to_each_importer_and_keep_private_names() {
    let dir = tempfile::tempdir().unwrap();
    let nested = dir.path().join("math");
    std::fs::create_dir(&nested).unwrap();
    std::fs::write(
        nested.join("light.bv"),
        include_str!("../examples/geometry/lighting.bv"),
    )
    .unwrap();
    std::fs::write(
        nested.join("bridge.bv"),
        r#"
        import { inner: illumination } from "./light.bv";
        defn illumination(x: Float, y: Float) -> Float { term inner(x,y); };
    "#,
    )
    .unwrap();
    let shader = SHARED
        .replace("./lighting.bv", "./math/bridge.bv")
        .replace("{ illumination }", "{ gain: illumination }")
        .replace("term illumination(", "term gain(");
    let path = dir.path().join("main.abv");
    std::fs::write(&path, &shader).unwrap();
    for mode in ["check", "explain"] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
        cmd.arg(mode);
        if mode == "explain" {
            cmd.arg("graphics")
                .arg(&path)
                .args(SHARED_ARGS.split_whitespace());
        } else {
            cmd.arg(&path);
        }
        let output = cmd.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        if mode == "explain" {
            assert!(String::from_utf8_lossy(&output.stdout).contains("fragment +"));
        }
    }
    let [_, frag, _] = build(dir.path(), &shader, SHARED_ARGS).unwrap();
    assert!(frag.contains("dot(") && frag.contains(" + "));
    let hidden = shader.replace("0.25", "wrapped(0.25)");
    assert!(
        build(dir.path(), &hidden, SHARED_ARGS)
            .unwrap_err()
            .contains("unknown graphics function wrapped")
    );
}

#[test]
fn imported_code_cannot_capture_caller_names_or_discard_contracts() {
    let dir = tempfile::tempdir().unwrap();
    let shader = format!("{SHARED}\ndefn secret(x: Float) -> Float {{ term x; }};");
    for (body, reason) in [
        (
            "defn illumination(x: Float, y: Float) -> Float { term secret(x); };",
            "unknown graphics function secret",
        ),
        (
            "defn illumination(x: Float, y: Float) [x > 0.0][true] -> Float { term x; };",
            "unconstrained defn",
        ),
        (
            "defn illumination(x: Int, y: Float) -> Float { term y; };",
            "expected Int",
        ),
        (
            "defn illumination(x: Float, y: Float) -> Int { term x; };",
            "return",
        ),
        ("let state: Float = 0.0;", "pure defn"),
        (
            "defn another(x: Float) -> Float { term x; };",
            "no defn illumination",
        ),
        (
            r#"import { illumination } from "./lighting.bv";"#,
            "cyclic graphics import",
        ),
    ] {
        std::fs::write(dir.path().join("lighting.bv"), body).unwrap();
        let err = build(dir.path(), &shader, SHARED_ARGS).unwrap_err();
        assert!(err.contains("lighting.bv") && err.contains(reason), "{err}");
        assert!(!dir.path().join("fixture.vert.glsl").exists());
    }
}

#[test]
fn nested_intrinsic_failure_names_target_alias_and_real_helper() {
    let dir = tempfile::tempdir().unwrap();
    let shader = SHARED
        .replace("{ illumination }", "{ gain: illumination }")
        .replace("term illumination(", "term gain(");
    let path = dir.path().join("draw.abv");
    std::fs::write(&path, &shader).unwrap();
    let helper = include_str!("../examples/geometry/lighting.bv")
        .replace("(cosine + 1.0) * 0.5", "Sqrt#(cosine)");
    std::fs::write(dir.path().join("lighting.bv"), helper).unwrap();
    for (mode, profile) in [
        ("check", "graphics check (unbound)"),
        ("explain", "logical graphics draw shade"),
        ("build", "webgl2 draw shade"),
    ] {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_brievc"));
        cmd.arg(mode);
        match mode {
            "build" => {
                cmd.args(["--target", "webgl2", "--out"]).arg(dir.path());
            }
            "explain" => {
                cmd.arg("graphics");
            }
            _ => {}
        }
        cmd.arg(&path);
        if mode != "check" {
            cmd.args(SHARED_ARGS.split_whitespace());
        }
        let out = cmd.output().unwrap();
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!out.status.success() && out.stdout.is_empty(), "{err}");
        for part in [
            profile,
            "intrinsic Sqrt#",
            "host",
            "call path: shade -> gain (illumination in ",
            "lighting.bv) -> wrapped",
        ] {
            assert!(err.contains(part), "missing {part} in {err}");
        }
        assert!(!err.contains("import the intended operation"));
    }
    assert!(!dir.path().join("draw.vert.glsl").exists());
}

#[test]
fn late_webgl_error_traces_the_live_transfer_only() {
    let source = PAINT.replace("{ raster }", "{ raster, linear }").replace(
        "term raster(clip, tint);",
        "let unused = raster(clip, linear(tint)); term transfer(clip, tint);",
    );
    let source = format!(
        "{source}\ndefn transfer(c: Vector<Float32,4>, v: Vector<Float32,4>) {{ term raster(c, linear(v)); }};"
    );
    inspect(&source, BASIC).expect("logical interpolation is valid");
    let args = format!("{BASIC} --target webgl2");
    let error = inspect(&source, &args).unwrap_err();
    for part in [
        "webgl2 draw paint",
        "screen-linear",
        "call path: paint -> transfer -> raster linear",
        "perspective",
    ] {
        assert!(error.contains(part), "{error}");
    }
    inspect(&source.replace("linear(v)", "v"), &args).expect("dead transfer ignored");
}

const CHOICES: &str = include_str!("fixtures/graphics/choices.abv");
const CHOICE_ARGS: &str = "--entry shade --vertex clip,axis --draw weights";

#[test]
fn guarded_power_stays_in_the_selected_region() {
    let report = inspect(CHOICES, CHOICE_ARGS).unwrap();
    assert_eq!(report.matches("fragment choice").count(), 3);
    let line = CHOICES
        .lines()
        .position(|l| l.starts_with("defn power"))
        .unwrap()
        + 1;
    assert!(report.contains(&format!("defn {line}:1")), "{report}");
    let dir = tempfile::tempdir().unwrap();
    let [vertex, fragment, _] = build(dir.path(), CHOICES, CHOICE_ARGS).unwrap();
    assert!(!vertex.contains("if ("));
    assert_eq!(fragment.matches("dot(").count(), 1);
    let mut depth = 0;
    let mut products = 0;
    for line in fragment.lines() {
        if line.contains("if (") {
            depth += 1;
        }
        if line.trim() == "}" {
            depth -= 1;
        }
        if line.contains(" * ") {
            assert_eq!(depth, if products == 0 { 2 } else { 3 }, "{fragment}");
            products += 1;
        }
    }
    assert_eq!(products, 4);
}

#[test]
fn comparison_controls_the_rate_even_with_constant_results() {
    let prefix = CHOICES.split("    term match").next().unwrap();
    for expression in [
        "match x > 0.0 { false => 0.0, true => 1.0, }",
        "match x { x when x > 0.0 => 1.0, _ => 0.0, }",
    ] {
        let source = format!("{prefix}    term {expression};\n}};");
        let report = inspect(&source, CHOICE_ARGS).unwrap();
        assert!(report.contains("fragment choice"), "{report}");
        build(tempfile::tempdir().unwrap().path(), &source, CHOICE_ARGS).unwrap();
    }
}

#[test]
fn choices_reject_invalid_arms_before_publication() {
    let options = format!("{CHOICE_ARGS} --target webgl2");
    for (from, to, reason) in [
        ("when x > 0.0", "when x", "Bool condition"),
        ("_ => 0.0,", "", "incomplete graphics match"),
        ("_ => 0.0,", "_ => 0.0, _ => 1.0,", "unreachable"),
        ("_ => 0.0,", "_ => weights,", "choice results differ"),
        ("_ => 0.0,", "_ => n,", "unbound graphics value n"),
        (
            "_ => 0.0,",
            "_ => dot(raster(clip, axis),weights),",
            "conditional raster",
        ),
        ("_ => 0.0,", "_ => dot(axis,weights),", "G042"),
        (
            "term fourth * fourth;",
            "let unused = fourth;",
            "final term",
        ),
        (
            "term fourth * fourth;",
            "term fourth * fourth; x = 1.0;",
            "final term",
        ),
    ] {
        let candidate = CHOICES.replace(from, to);
        rejects(&candidate, &options, reason);
        let fresh = tempfile::tempdir().unwrap();
        let error =
            build(fresh.path(), &candidate, CHOICE_ARGS).expect_err("invalid choice accepted");
        assert!(error.contains(reason), "{error}");
        for suffix in ["vert.glsl", "frag.glsl", "bindings.json"] {
            assert!(!fresh.path().join(format!("fixture.{suffix}")).exists());
        }
    }
}

#[test]
fn guarded_locals_shadow_without_leaking_and_preserve_fallthrough() {
    let source = CHOICES.replace(
        "let square = x * x;",
        "let x = x * x; when x > 2.0 { term x; }; let square = x;",
    );
    let [_, fragment, _] =
        build(tempfile::tempdir().unwrap().path(), &source, CHOICE_ARGS).unwrap();
    assert_eq!(fragment.matches("if (").count(), 4);
    rejects(
        &source.replace("term 0.0;", "term square;"),
        CHOICE_ARGS,
        "unbound graphics value square",
    );
    rejects(
        &source.replace("let square = x;", "let x = x; let square = x;"),
        CHOICE_ARGS,
        "duplicate binding x",
    );
}

#[test]
fn integer_choice_is_logical_only_until_webgl_has_an_integer_contract() {
    let control = include_str!("fixtures/graphics/decision.abv");
    let source = control.replace("fourth * fourth;", "match 0 { 0 => fourth, _ => x, };");
    assert!(
        inspect(&source, CHOICE_ARGS)
            .unwrap()
            .contains("fragment choice")
    );
    rejects(
        &source,
        &format!("{CHOICE_ARGS} --target webgl2"),
        "integer width",
    );
}

#[test]
fn legal_domains_follow_bindings_and_actual_consumers() {
    let source = CHOICES.split("    let x =").next().unwrap().to_owned()
        + "    let scale = power(dot(weights, weights)); term raster(clip, axis * scale); };";
    for (bindings, expected) in [
        (
            CHOICE_ARGS,
            "control draw-uniform, legal vertex+fragment, used vertex",
        ),
        (
            "--entry shade --vertex clip,axis,weights",
            "control potentially varying via",
        ),
    ] {
        let report = inspect(&source, bindings).unwrap();
        assert!(report.contains(expected), "{report}");
        if bindings != CHOICE_ARGS {
            assert!(report.contains("legal vertex, used vertex"), "{report}");
        }
        let [v, f, _] = build(tempfile::tempdir().unwrap().path(), &source, bindings).unwrap();
        assert!(v.contains("if (") && !f.contains("if ("));
    }
    let shared = source.replace("axis * scale)", "axis * scale) * scale");
    let report = inspect(&shared, CHOICE_ARGS).unwrap();
    assert!(
        report.contains("legal vertex+fragment, used vertex+fragment"),
        "{report}"
    );
    rejects(&shared, "--entry shade --vertex clip,axis,weights", "G042");
}

#[test]
fn uniform_helper_in_varying_control_reconverges_after_the_join() {
    let source = CHOICES.split("    term match").next().unwrap().to_owned()
        + "    let u = dot(weights, weights);
             let y = match x > 0.0 { true => power(u), false => x, };
             term y + power(u); };";
    let report = inspect(&source, CHOICE_ARGS).unwrap();
    assert!(
        report.contains("(Draw), control potentially varying via"),
        "{report}"
    );
    assert!(report.contains("legal fragment, used fragment"), "{report}");
    assert!(
        report.contains("(Draw), control draw-uniform, legal vertex+fragment, used fragment"),
        "{report}"
    );
    let [_, f, _] = build(tempfile::tempdir().unwrap().path(), &source, CHOICE_ARGS).unwrap();
    assert_eq!(f.matches("if (").count(), 3);
}

#[test]
fn unsupported_operations_and_crossings_explain_the_controlling_helper() {
    for (replacement, expected) in [
        ("Barrier#()", "intrinsic Barrier#"),
        ("Dfdx#(x)", "intrinsic Dfdx#"),
    ] {
        let source = CHOICES.replace("fourth * fourth", replacement);
        let err = inspect(&source, &format!("{CHOICE_ARGS} --target webgl2")).unwrap_err();
        for part in [
            expected,
            "defn power at 5:1",
            "controlled by",
            "shade -> power",
            "webgl2",
        ] {
            assert!(err.contains(part), "{err}");
        }
        assert!(build(tempfile::tempdir().unwrap().path(), &source, CHOICE_ARGS).is_err());
    }
    let bad = CHOICES.replace("power(n * n)", "dot(axis, weights)");
    let err = inspect(&bad, CHOICE_ARGS).unwrap_err();
    for part in [
        "G042",
        "input axis",
        "fragment",
        "raster(clip, payload)",
        "controlled by",
        "defn shade at",
    ] {
        assert!(err.contains(part), "{err}");
    }
}

#[test]
fn edge_selector_is_evaluated_once_and_partial_division_stays_in_fallback() {
    let source = include_str!("fixtures/graphics/edges.abv");
    let [vertex, fragment, _] = build(
        tempfile::tempdir().unwrap().path(),
        source,
        "--entry shade --vertex clip,coordinate --draw probe",
    )
    .unwrap();
    assert!(!vertex.contains("if ("));
    let mut arms = Vec::new();
    let mut products = Vec::new();
    let mut divisions = Vec::new();
    for line in fragment.lines().map(str::trim) {
        if line.starts_with("if (") {
            arms.push(true);
        }
        if line == "} else {" {
            assert_eq!(arms.pop(), Some(true));
            arms.push(false);
        }
        if line == "}" && !arms.is_empty() {
            arms.pop();
        }
        if line.contains(" * ") {
            products.push(arms.clone());
        }
        if line.contains(" / ") {
            divisions.push(arms.clone());
        }
    }
    // One selector before the split, one scale in the selected helper.
    assert_eq!(products, [vec![], vec![true]], "{fragment}");
    // At x=1 this denominator would vanish if hoisted into the parent.
    assert_eq!(divisions, [vec![false]], "{fragment}");
    assert!(arms.is_empty());
}

const FOLD: &str = include_str!("fixtures/graphics/fold.abv");
const FOLD_ARGS: &str = "--entry shade --vertex clip,coordinate";

#[test]
fn known_choices_prune_only_dead_work_and_keep_the_draw_interface() {
    let out = tempfile::tempdir().unwrap();
    let compile = |mode: &str| build(out.path(), FOLD, &format!("{FOLD_ARGS} {mode}")).unwrap();
    let [v, f, meta] = compile("--graphics-opt on");
    let [rv, rf, reference] = compile("--graphics-opt off");
    assert_eq!(v, rv);
    assert_eq!(f.matches("if (").count(), 1, "{f}");
    assert!(rf.matches("if (").count() > 1 && rf.contains(" * "));
    assert!(!f.contains(" * "));
    assert!(f.contains(" + ") && f.contains(" / "));
    let layout = |text: &str| {
        let mut layout: serde_json::Value = serde_json::from_str(text).unwrap();
        layout.as_object_mut().unwrap().remove("sourceMap");
        layout
    };
    assert_eq!(layout(&meta), layout(&reference));
    assert_eq!(build(out.path(), FOLD, FOLD_ARGS).unwrap(), [v, f, meta]);
    let report = inspect(FOLD, &format!("{FOLD_ARGS} --target webgl2")).unwrap();
    for reason in ["proven true", "proven false", "predicate not proven"] {
        assert!(report.contains(reason), "{report}");
    }
}

#[test]
fn known_choices_cannot_hide_invalid_arms_or_profile_errors() {
    for mode in ["on", "off"] {
        let args = format!("{FOLD_ARGS} --graphics-opt {mode}");
        for (arm, reason) in [
            ("true", "choice results differ"),
            ("Dfdx#(x)", "intrinsic Dfdx#"),
            ("match 0 { 0 => x, _ => x, }", "integer width"),
        ] {
            let source = FOLD.replace("x * x", arm);
            rejects(&source, &format!("{args} --target webgl2"), reason);
            let dir = tempfile::tempdir().unwrap();
            let error = build(dir.path(), &source, &args).unwrap_err();
            assert!(error.contains(reason), "{error}");
            assert!(!dir.path().join("fixture.frag.glsl").exists());
        }
    }
}

#[test]
fn folding_preserves_clip_and_shared_producers_even_if_reader_is_dead() {
    let source = FOLD.split("    let active").next().unwrap().to_owned()
        + "    let shared = x * x; when false { term shared + x; }; term shared; };";
    let out = tempfile::tempdir().unwrap();
    let [_, f, _] = build(out.path(), &source, FOLD_ARGS).unwrap();
    assert_eq!(f.matches(" * ").count(), 1);
    assert!(!f.contains(" + "));
    let constant = source.replace("term shared;", "term 0.5;");
    let [v, f, _] = build(out.path(), &constant, FOLD_ARGS).unwrap();
    assert!(v.contains("gl_Position"));
    assert!(!f.contains(" * "));
    rejects(
        FOLD,
        &format!("{FOLD_ARGS} --graphics-opt off"),
        "requires --target",
    );
    rejects(
        FOLD,
        &format!("{FOLD_ARGS} --target webgl2 --graphics-opt maybe"),
        "on or off",
    );
}

#[test]
fn known_vertex_choice_and_nested_shared_inputs_survive_specialisation() {
    let source = FOLD.split("    let x = raster").next().unwrap().to_owned()
        + "    let x = select(coordinate, true); term raster(clip, x); };";
    let out = tempfile::tempdir().unwrap();
    let [v, _, _] = build(out.path(), &source, FOLD_ARGS).unwrap();
    assert!(
        v.contains(" + ") && !v.contains("if (") && !v.contains(" * "),
        "{v}"
    );
    let alias = source.replace(
        "select(coordinate, true)",
        "match false { true => coordinate, false => coordinate, }",
    );
    let report = inspect(&alias, &format!("{FOLD_ARGS} --target webgl2")).unwrap();
    assert!(report.contains("proven false"), "{report}");
    let unknown = source.replace(
        "select(coordinate, true)",
        "select(coordinate, coordinate > 0.0)",
    );
    let [v, _, _] = build(out.path(), &unknown, FOLD_ARGS).unwrap();
    assert_eq!(v.matches("if (").count(), 1);
}

const REUSE: &str = include_str!("fixtures/graphics/reuse.abv");

#[test]
fn parent_results_dominate_both_arms_but_siblings_stay_independent() {
    let out = tempfile::tempdir().unwrap();
    let [_, reference, _] = build(
        out.path(),
        REUSE,
        &format!("{FOLD_ARGS} --graphics-opt off"),
    )
    .unwrap();
    let [_, shader, _] = build(out.path(), REUSE, FOLD_ARGS).unwrap();
    assert_eq!(reference.matches(" * ").count(), 8);
    assert_eq!(shader.matches(" * ").count(), 4, "{shader}");
    let (parent, arms) = shader.split_once("if (").unwrap();
    let (yes, no) = arms.split_once("} else {").unwrap();
    assert_eq!(parent.matches(" * ").count(), 2);
    assert_eq!(yes.matches(" * ").count(), 1);
    assert_eq!(no.matches(" * ").count(), 1);
    let args = format!("{FOLD_ARGS} --target webgl2");
    let report = inspect(REUSE, &args).unwrap();
    assert_eq!(report.matches(" reuse %").count(), 4, "{report}");
    assert!(
        !inspect(REUSE, &format!("{args} --graphics-opt off"))
            .unwrap()
            .contains(" reuse %")
    );
    assert_eq!(shader, build(out.path(), REUSE, FOLD_ARGS).unwrap()[1]);
}

#[test]
fn no_reuse_after_join_or_from_discarded_arms() {
    let out = tempfile::tempdir().unwrap();
    let source = REUSE
        .replace("let common = scaled(x);", "")
        .replace("common + delta", "scaled(x) + delta");
    let [_, f, _] = build(out.path(), &source, FOLD_ARGS).unwrap();
    assert_eq!(f.matches(" * ").count(), 8, "{f}");
    let folded = source.replace("match x > 0.0", "match false");
    let [_, f, _] = build(out.path(), &folded, FOLD_ARGS).unwrap();
    assert_eq!(f.matches(" * ").count(), 5, "{f}");
}

#[test]
fn reuse_requires_exact_operands_and_preserves_distinct_transfers() {
    let prefix = REUSE.split("    let common").next().unwrap();
    let out = tempfile::tempdir().unwrap();
    for (expr, count) in [
        ("(x * 1.0) + (x * 1.0)", 1),
        ("(x * 1.0) + (1.0 * x)", 2),
        ("(x * 1.0) + (x * 1.0000001192092896)", 2),
        ("(x * x) + (x * raster(clip, coordinate))", 2),
    ] {
        let source = format!("{prefix} term {expr}; }};");
        let [_, f, _] = build(out.path(), &source, FOLD_ARGS).unwrap();
        assert_eq!(f.matches(" * ").count(), count, "{f}");
    }
}

#[test]
fn identical_uniform_calls_in_different_stages_need_separate_definitions() {
    let source = CHOICES.split("    let x =").next().unwrap().to_owned()
        + "    let a = dot(weights, weights);
             let b = dot(weights, weights);
             let c = dot(weights, weights);
             term raster(clip, axis * a) * (b + c); };";
    let [v, f, _] = build(tempfile::tempdir().unwrap().path(), &source, CHOICE_ARGS).unwrap();
    assert_eq!(v.matches("dot(").count(), 1, "{v}");
    assert_eq!(f.matches("dot(").count(), 1, "{f}");
}

fn host(dir: &std::path::Path) -> serde_json::Value {
    serde_json::from_slice(&std::fs::read(dir.join("fixture.host.json")).unwrap()).unwrap()
}

fn check_bundle(dir: &std::path::Path, args: &str) -> Result<(), String> {
    let output = Command::new(env!("CARGO_BIN_EXE_brievc"))
        .args(["build", "--check-bundle", "--target", "webgl2"])
        .arg(dir.join("fixture.abv"))
        .arg("--out")
        .arg(dir)
        .args(args.split_whitespace())
        .output()
        .unwrap();
    output
        .status
        .success()
        .then_some(())
        .ok_or_else(|| String::from_utf8_lossy(&output.stderr).into_owned())
}

#[test]
fn host_fields_are_relocatable_and_preserve_unused_source_inputs() {
    let first = tempfile::tempdir().unwrap();
    let second = tempfile::tempdir().unwrap();
    build(first.path(), LIGHT, LIT).unwrap();
    build(
        second.path(),
        LIGHT,
        "--entry shade --draw light,projection --vertex normal,position --instance model",
    )
    .unwrap();
    let bytes = |dir: &std::path::Path| std::fs::read(dir.join("fixture.host.json")).unwrap();
    assert_eq!(bytes(first.path()), bytes(second.path()));
    let desc = host(first.path());
    assert_eq!(desc["entry"], "shade");
    let fields = desc["fields"].as_array().unwrap();
    assert_eq!(fields.len(), 5);
    assert_eq!(
        fields[2]["parameter"],
        serde_json::json!({"line":5,"column":12})
    );
    assert_eq!(fields[2]["rate"], "instance");
    assert_eq!(fields[3]["rate"], "draw");
    assert_eq!(fields[4]["stages"], "fragment");

    let args = "--entry shade --vertex clip,s --draw light";
    build(first.path(), SURFACE, args).unwrap();
    let desc = host(first.path());
    let unused = desc["fields"]
        .as_array()
        .unwrap()
        .iter()
        .find(|f| f["path"] == "s.material.unused")
        .unwrap();
    assert_eq!(unused["type"], "Int");
    assert_eq!(unused["stages"], "unused");
    assert!(unused["binding"].is_null() && unused["layout"].is_null());
    let implicit = PAINT.replace("paint(clip:", "paint(spare, clip:");
    build(
        first.path(),
        &implicit,
        "--entry paint --vertex clip,tint --draw spare",
    )
    .unwrap();
    assert_eq!(host(first.path())["fields"][0]["parameter"]["column"], 12);
}

#[test]
fn check_bundle_detects_changed_dependencies_and_never_repairs_files() {
    let temp = tempfile::tempdir().unwrap();
    let dir = temp.path();
    let helper = dir.join("lighting.bv");
    let source = include_str!("../examples/geometry/lighting.bv");
    std::fs::write(&helper, source).unwrap();
    let original = build(dir, SHARED, SHARED_ARGS).unwrap();
    check_bundle(dir, SHARED_ARGS).unwrap();
    let before = host(dir);
    std::fs::write(&helper, format!("// same output\n{source}")).unwrap();
    assert!(
        check_bundle(dir, SHARED_ARGS)
            .unwrap_err()
            .contains("fixture.host.json")
    );
    assert_eq!(host(dir), before);
    assert_eq!(build(dir, SHARED, SHARED_ARGS).unwrap(), original);
    assert_ne!(
        before["blake3"]["sourceGraph"],
        host(dir)["blake3"]["sourceGraph"]
    );
    for suffix in ["vert.glsl", "frag.glsl", "bindings.json", "host.json"] {
        let path = dir.join(format!("fixture.{suffix}"));
        let saved = std::fs::read(&path).unwrap();
        std::fs::write(&path, "other draw").unwrap();
        assert!(check_bundle(dir, SHARED_ARGS).unwrap_err().contains(suffix));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "other draw");
        std::fs::write(path, saved).unwrap();
    }
    let blocker = dir.join("fixture.host.json");
    std::fs::remove_file(&blocker).unwrap();
    assert!(check_bundle(dir, SHARED_ARGS).is_err());
    std::fs::create_dir(blocker).unwrap();
    assert!(build(dir, LIGHT, LIT).is_err());
    assert_eq!(
        std::fs::read_to_string(dir.join("fixture.vert.glsl")).unwrap(),
        original[0]
    );
}
