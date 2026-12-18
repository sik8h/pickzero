// 이름 변경(0.6.4): 환경변수 FREEAIHUB_*와 빌드 cfg freeaihub_*는
// 기존 빌드·사용자 호환성을 위해 옛 이름을 유지한다.
fn main() {
    // 평가 문항 내장 게이트(0.6.2): eval_questions*.json 12개는
    // 개발(debug_assertions)·시험(cfg(test)) 빌드에만 include_str!로
    // 들어가고, 프로덕션 릴리스(NSIS) 빌드에서는 제외된다.
    // 릴리스에서도 문항을 넣으려면 빌드 때
    // FREEAIHUB_INCLUDE_EVAL=1 을 명시해야 한다(기본 제외).
    println!("cargo::rustc-check-cfg=cfg(freeaihub_include_eval)");
    println!("cargo:rerun-if-env-changed=FREEAIHUB_INCLUDE_EVAL");
    if std::env::var("FREEAIHUB_INCLUDE_EVAL")
        .map(|v| v == "1" || v.eq_ignore_ascii_case("true"))
        .unwrap_or(false)
    {
        println!("cargo:rustc-cfg=freeaihub_include_eval");
    }
    // 공개본(문항 제외) 대응: 본세트·홀드아웃1·2도 파일이 있을
    // 때만 cfg를 켠다. 파일이 없으면 eval.rs 상수가 None이 돼
    // 문항 없이 컴파일·시험이 되고 수치는 0으로 표시된다.
    for (name, cfg_name) in [
        ("eval_questions.json", "freeaihub_eval_main"),
        ("eval_questions_holdout.json", "freeaihub_eval_holdout"),
        ("eval_questions_holdout2.json", "freeaihub_eval_holdout2"),
    ] {
        println!("cargo::rustc-check-cfg=cfg({cfg_name})");
        println!("cargo:rerun-if-changed=src/{name}");
        if std::path::Path::new(&format!("src/{name}")).exists() {
            println!("cargo:rustc-cfg={cfg_name}");
        }
    }
    // 홀드아웃3~11(eval_questions_holdoutN.json)는 파일이 있으면 cfg를
    // 켜 eval.rs가 자동 포함하고, 없으면 해당 수치는 0으로 표시된다
    // (최종 판정 세트인 홀드아웃9가 없으면 합격 판정은 보류).
    // 세트별 역할·동결 시점은 eval.rs의 EVAL_SETS가 단일 기준이다.
    for n in 3..=11 {
        println!("cargo::rustc-check-cfg=cfg(freeaihub_holdout{n})");
        println!("cargo:rerun-if-changed=src/eval_questions_holdout{n}.json");
        if std::path::Path::new(&format!("src/eval_questions_holdout{n}.json")).exists() {
            println!("cargo:rustc-cfg=freeaihub_holdout{n}");
        }
    }
    // AppManifest 기본값이 permissions/**/*.toml 을 읽으므로
    // 계약 명령 권한은 permissions/pickzero.toml 이 단일 기준이다.
    // 여기에 commands 목록을 또 넣으면 allow-* 권한이 자동 생성돼 중복된다.
    //
    // Tauri 셸은 Windows 타깃에만 포함되므로(Cargo.toml), tauri_build도
    // Windows 타깃에서만 돌린다. Linux에서는 코어만 빌드·시험한다.
    // (tauri 의존성이 없는 타깃에서 tauri_build를 돌리면
    //  "missing cargo:dev instruction"으로 빌드 스크립트가 실패한다.)
    let target_os = std::env::var("CARGO_CFG_TARGET_OS").unwrap_or_default();
    if target_os == "windows" {
        tauri_build::build();
    }
}
