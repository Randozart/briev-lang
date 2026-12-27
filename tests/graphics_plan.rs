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
