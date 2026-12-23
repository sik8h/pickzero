//! 분류 3층: 트랜스포머 임베딩 코사인 유사도. (0.5.0)
//!
//! 모델: `ibm-granite/granite-embedding-97m-multilingual-r2`
//! (Apache-2.0, ModernBERT 97M·384차원, 한국어 포함 52언어 강화학습,
//! 접두사 없음). 공식 ONNX int8 파일
//! `onnx/model_quint8_avx2.onnx`(98,247,878바이트)와
//! `tokenizer.json`(25,301,672바이트)을 설치 폴더 `model/`에 동봉한다.
//! 해시 고정값과 라이선스 고지는 `licenses/MODEL_NOTICE.md` 참조.
//! 0.4.0 정적 임베딩(static-similarity-mrl-multilingual-v1 축소본)을
//! 이 트랜스포머로 교체했다(근거: design/10_트랜스포머후보.md).
//!
//! 추론: `ort` load-dynamic으로 설치 폴더의 공식
//! `onnxruntime.dll`(ONNX Runtime 1.31.0, exe 옆 배치)을 실행 때
//! 불러온다(design/10_ort교차빌드_실측.md). VC 런타임 DLL도 exe 옆에
//! 동봉해 깨끗한 PC에서도 뜨게 한다. 토큰화는 `tokenizers` 크레이트로
//! `tokenizer.json`을 그대로 읽는다(BPE, `<|startoftext|>` +
//! 본문 + `<|return|>`). 풀링은 공식 `1_Pooling/config.json`대로
//! CLS(첫 토큰)이며, ONNX 출력 `last_hidden_state`의 첫 행을 쓴다.
//! mean 풀링으로 잘못 구현하면 무증상 성능 저하가 보고돼 있어 주의.
//!
//! 모델·DLL이 없거나 손상되면 3층만 조용히 꺼지고(빈 점수) 앱은
//! 1층 키워드 + 2층 프로토타입으로 계속 동작한다. 패닉하지 않는다.
//! DLL 경로는 실행파일 옆 고정 경로만 허용하고(환경변수 변경 불가),
//! 로드 전에 동봉본 기준 SHA-256 상수와 대조해 불일치 시 로드하지
//! 않는다. 0.6.2 보안 감사 L2 반영으로 모델·토크나이저 파일과
//! (Windows) 동봉 VC 런타임 DLL 10종도 같은 방식으로 대조하며,
//! 불일치하면 해당 층(3층)만 끈다. 단, 실행파일이 직접 임포트하는
//! VC DLL은 OS 로더가 우리 코드보다 먼저 불러올 수 있어 그 부분은
//! 사전 검증이 불가능하다(가능 범위만 검증하고 정직하게 남긴다).
//! 프로토타입 762문장 임베딩은 사전계산 파일
//! `model/prototype_embeddings.bin`(문장 해시 포함)을 동봉해 시작
//! 계산을 없앴다. 파일이 아예 없으면 런타임에 다시 계산하고
//! (단일 추론 실측 약 25ms/문장이라 수 초), 파일이 있는데 기대
//! 길이·고정 SHA-256·유한값 검사를 통과하지 못하면 변조·손상으로
//! 보고 3층만 비활성화한다(1·2층은 계속 동작).
//! 주의: 이 양자화 그래프는 패딩이 CLS 벡터를 흔든다(실측: 패딩
//! 배치와 단일 추론의 자기 유사도 0.96~0.98). 그래서 프로토타입도
//! 질의와 같은 단일 추론(패딩 없음)으로 사전계산한다.
//!
//! 분야 점수는 분야 중심(예시문장 임베딩 평균)과 가장 닮은
//! 예시문장 1개의 코사인을 0.85:0.15로 섞은 값이다(2층과 같은 결합).
//!
//! 선형 프로브(2026-12-18): 질의 임베딩에 분야별 가중치 벡터
//! (24×384)를 내적한 점수를 결합 헤드 특징으로 함께 낸다.
//! 가중치는 강등 세트 712문항+프로토타입 762문장에 릿지 회귀
//! (원-핫 목표, λ=0.3)로 학습해 사전계산 파일 뒤쪽 프로브
//! 구간에 동봉한다(학습·교차검증 하네스는 classify.rs
//! `train_head_demoted_all`). 파일이 없거나 구간이 손상되면
//! 프로브 점수만 비고 나머지 층은 그대로 동작한다.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::Instant;

use crate::classify_proto::PROTOTYPES;

/// 임베딩 차원(모델 hidden_size).
pub const EMBED_DIM: usize = 384;
/// 모델 파일 이름(설치 폴더 `model/` 아래).
pub const MODEL_FILE: &str = "model_quint8_avx2.onnx";
/// 토크나이저 파일 이름(설치 폴더 `model/` 아래).
pub const TOKENIZER_FILE: &str = "tokenizer.json";
/// 패딩 토큰 id(`<|endoftext|>`, tokenizer.json padding 설정).
const PAD_ID: i64 = 179_935;
/// 종료 토큰 id(`<|return|>`). 긴 입력 절단 때 마지막에 유지한다.
const EOS_ID: i64 = 179_938;
/// 입력 토큰 상한. 모델은 32k까지 되지만 긴 문서 요약 입력의
/// 추론 시간을 묶어 둔다. 넘으면 앞+뒤 윈도우를 병합한다
/// (`window_ids`).
const MAX_TOKENS: usize = 512;

struct Engine {
    tokenizer: tokenizers::Tokenizer,
    session: Mutex<ort::session::Session>,
    // 환경 핸들을 세션보다 오래 살려 둔다.
    _env: ort::environment::Environment,
}

/// 동봉 onnxruntime 라이브러리의 기대 SHA-256(소문자 hex).
/// 출처: `licenses/MODEL_NOTICE.md`에 기록된 공식 ONNX Runtime
/// 1.31.0 win-x64 `onnxruntime.dll` 해시이며, 동봉 파일
/// `resources/runtime/onnxruntime.dll` 실측값과 일치함을 확인했다.
/// 비Windows 값은 개발·시험용으로만 동봉한 `libonnxruntime.so`
/// (배포물에는 들어가지 않음)의 실측 해시다. 라이브러리를 교체하면
/// 이 상수와 MODEL_NOTICE를 함께 갱신해야 3층이 다시 켜진다.
#[cfg(windows)]
const EXPECTED_ORT_LIB_SHA256: &str =
    "0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c";
#[cfg(not(windows))]
const EXPECTED_ORT_LIB_SHA256: &str =
    "469849977cb60744ea160927e1a3a0643fd4c55c0aff743251c6d293402e334e";

/// 동봉 모델·토크나이저의 기대 SHA-256(소문자 hex, 0.6.2 L2).
/// 출처: `licenses/MODEL_NOTICE.md` 기록값이며 동봉 파일
/// `resources/model/` 실측과 일치함을 확인했다. 파일을 교체하면
/// 이 상수와 MODEL_NOTICE를 함께 갱신해야 3층이 다시 켜진다.
const EXPECTED_MODEL_SHA256: &str =
    "a6022dd8220ea6f6595562a1328ee216f4a94faa55362f2f4747c80f1e78772e";
const EXPECTED_TOKENIZER_SHA256: &str =
    "4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f";

/// 동봉 VC 런타임 DLL 10종의 기대 SHA-256(0.6.2 L2, Windows 전용
/// 검증). 출처: 동봉 파일 `resources/runtime/` 실측값
/// (Visual Studio 2022 CRT Redistributable x64 14.44.35112,
/// MODEL_NOTICE 참조). 설치 폴더에 파일이 있을 때만 대조하고,
/// 없으면 시스템 VC 런타임 사용 가능성을 막지 않는다. 불일치
/// 파일이 있으면 ORT를 불러오지 않고 3층만 끈다.
#[cfg(any(windows, test))]
const EXPECTED_VC_DLL_SHA256: &[(&str, &str)] = &[
    (
        "concrt140.dll",
        "2405355f0a58067b258f8df33c327e3a3d716eaac5a3a5aebb757842d85bd376",
    ),
    (
        "msvcp140.dll",
        "0f885b509a685d2bbfa652fed26b5fb31d88fbdab0a978c641d1c7b8aa460aa9",
    ),
    (
        "msvcp140_1.dll",
        "bfad5aef4c63a669e3c140655cdfdf395b6c979b400a447bd5dcb65ed8826c3d",
    ),
    (
        "msvcp140_2.dll",
        "3ea06f0ee098b4823cb79599df3780e7f23cce52c19aac31d2a0d47efe33a5e9",
    ),
    (
        "msvcp140_atomic_wait.dll",
        "640b2aefced484d0368eea5bdd06addd0658a3a70a49256e560d6923b404a479",
    ),
    (
        "msvcp140_codecvt_ids.dll",
        "f2069a52880ec885ee7f0511186100eb7fada0411a2b4948fafea7735b878a18",
    ),
    (
        "vccorlib140.dll",
        "19839407c3fdbc824e5bce189bf68ddf8097f12ec28b757797ffa0415c144ddd",
    ),
    (
        "vcruntime140.dll",
        "d5e4d9a3e835fa679450145d6a7d94e36573a509317111904d9b3712c30d9066",
    ),
    (
        "vcruntime140_1.dll",
        "1f2d41c4aa5db0bc33ebf7b66d72943a817d7ce6cbe880502a9403823633093f",
    ),
    (
        "vcruntime140_threads.dll",
        "219915cf20822f34d5e7c1fdd4e21ae7f3396881096c51036225fb8f84b47afa",
    ),
];

/// 리소스를 찾는 고정 루트들. 환경변수로 경로를 바꿀 수 없다
/// (과거 `FREEAIHUB_RESOURCE_DIR`/`FREEAIHUB_ORT_LIB`는 임의 DLL
/// 로드 통로가 될 수 있어 제거했다). 배포 빌드는 실행파일 옆
/// 폴더(와 그 아래 `resources/`)만 본다. 디버그 빌드만 컴파일
/// 시점에 박힌 소스 트리 `resources/`를 추가로 본다(cargo test용,
/// 실행 때 바꿀 수 없는 경로다).
fn resource_roots() -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            roots.push(dir.to_path_buf());
            roots.push(dir.join("resources"));
        }
    }
    #[cfg(debug_assertions)]
    roots.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources"));
    roots
}

/// 고정 루트들에서 파일을 찾는다. 설치 레이아웃(NSIS 리소스는
/// 설치 폴더 바로 아래에 놓인다)과 개발 레이아웃을 모두 본다.
fn find_file(rel_candidates: &[&str]) -> Option<PathBuf> {
    for root in resource_roots() {
        for rel in rel_candidates {
            let path = root.join(rel);
            if path.is_file() {
                return Some(path);
            }
        }
    }
    None
}

fn ort_lib_candidates() -> Vec<&'static str> {
    if cfg!(windows) {
        vec!["onnxruntime.dll", "runtime/onnxruntime.dll"]
    } else {
        vec!["libonnxruntime.so", "runtime/libonnxruntime.so"]
    }
}

/// 로드할 onnxruntime 라이브러리 경로. 고정 루트 아래 고정
/// 상대경로만 허용하며 환경변수는 보지 않는다.
fn ort_lib_path() -> Option<PathBuf> {
    find_file(&ort_lib_candidates())
}

/// 바이트열의 SHA-256(hex). 검증된 `sha2` 크레이트를
/// 쓴다(자체 구현 제거, 0.6.0). 고정 해시 상수와 대조 동작은 그대로다.
fn sha256_hex(data: &[u8]) -> String {
    use sha2::Digest;
    sha2::Sha256::digest(data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

/// 파일 전체의 SHA-256(hex). 64KiB씩 흘려 읽어 큰 DLL도
/// 메모리에 통째로 올리지 않는다.
fn sha256_file_hex(path: &Path) -> Result<String, String> {
    let mut file =
        std::fs::File::open(path).map_err(|e| format!("해시 대조용 파일 열기 실패: {e}"))?;
    use sha2::Digest;
    let mut hasher = sha2::Sha256::new();
    let mut chunk = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut chunk)
            .map_err(|e| format!("해시 대조용 파일 읽기 실패: {e}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&chunk[..read]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect())
}

/// 파일 해시가 기대값과 같은지 대조한다. 다르면 오류를 돌려
/// 호출 쪽이 3층만 비활성화하게 한다(앱은 1·2층으로 계속 동작).
fn verify_file_hash(path: &Path, expected_sha256: &str, label: &str) -> Result<(), String> {
    let actual = sha256_file_hex(path)?;
    if actual != expected_sha256 {
        return Err(format!(
            "{label} 해시 불일치({}): 기대 {expected_sha256}, 실제 {actual}",
            path.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
fn verify_ort_lib(path: &Path, expected_sha256: &str) -> Result<(), String> {
    verify_file_hash(path, expected_sha256, "onnxruntime")
}

/// 동봉 VC 런타임 DLL 검증 대상(Windows, 0.6.2 L2). ORT
/// 라이브러리와 같은 폴더(exe 옆)에 있는 파일만 대조한다. 없는
/// 파일은 시스템 런타임 사용을 막지 않기 위해 건너뛴다.
/// 실행파일 직접 임포트분은 OS 로더가 먼저 불러올 수 있어
/// 사전 검증 범위 밖이다.
#[cfg(windows)]
fn vc_dll_hash_jobs(dir: &Path) -> Vec<(PathBuf, &'static str, &'static str)> {
    EXPECTED_VC_DLL_SHA256
        .iter()
        .map(|(name, expected)| (dir.join(name), *expected, "VC 런타임 DLL"))
        .filter(|(path, _, _)| path.is_file())
        .collect()
}

/// 파일 해시들을 병렬로 대조한다(BA2 워밍업 단축). 검증 자체는
/// 약화하지 않는다: 전부 통과하기 전에는 어느 파일도 로드·파싱하지
/// 않고, 오류는 입력 순서(ORT→VC→모델→토크나이저) 기준 첫 오류를
/// 돌려줘 직렬 검증과 같은 실패 판정을 유지한다. 스레드를 못
/// 띄우면 그 파일만 현재 스레드에서 검증한다.
fn verify_hashes_parallel(jobs: &[(PathBuf, &str, &str)]) -> Result<(), String> {
    if jobs.len() <= 1 {
        for (path, expected, label) in jobs {
            verify_file_hash(path, expected, label)?;
        }
        return Ok(());
    }
    let results: Vec<Result<(), String>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(jobs.len());
        for (path, expected, label) in jobs {
            let spawned = std::thread::Builder::new()
                .name("pickzero-hash-verify".to_string())
                .spawn_scoped(scope, move || verify_file_hash(path, expected, label));
            match spawned {
                Ok(handle) => handles.push(Some(handle)),
                // 스레드 생성 실패 시 직렬로 검증한다(검증 생략 없음).
                Err(_) => handles.push(None),
            }
        }
        jobs.iter()
            .zip(handles)
            .map(|((path, expected, label), handle)| match handle {
                Some(handle) => handle
                    .join()
                    .unwrap_or_else(|_| Err(format!("{label} 해시 검증 스레드 실패"))),
                None => verify_file_hash(path, expected, label),
            })
            .collect()
    });
    for result in results {
        result?;
    }
    Ok(())
}

fn load_engine() -> Result<Engine, String> {
    // DLL 로드 전에 텔레메트리를 끈다(0.5.3 보안). ORT는 환경
    // 생성 시점에 이 변수를 읽으므로 init_from보다 먼저 둔다.
    std::env::set_var("ORT_DISABLE_TELEMETRY", "1");
    let lib = ort_lib_path().ok_or_else(|| "onnxruntime 라이브러리를 찾지 못함".to_string())?;
    let model = find_file(&[&format!("model/{MODEL_FILE}"), MODEL_FILE])
        .ok_or_else(|| "임베딩 모델 파일을 찾지 못함".to_string())?;
    let tokenizer_path = find_file(&[&format!("model/{TOKENIZER_FILE}"), TOKENIZER_FILE])
        .ok_or_else(|| "토크나이저 파일을 찾지 못함".to_string())?;
    // 임의 코드 로드·파서 입력을 막기 위해 dlopen·파싱 전에 전부
    // 해시부터 대조한다(0.6.2 L2). 파일끼리 독립이라 병렬로
    // 검증하되(BA2, 약 144MB 직렬 해시 단축), 전부 통과하기
    // 전에는 아래 로드·파싱을 시작하지 않는다. 불일치하면
    // 3층만 꺼지고 앱은 계속 동작한다.
    let mut jobs: Vec<(PathBuf, &str, &str)> =
        vec![(lib.clone(), EXPECTED_ORT_LIB_SHA256, "onnxruntime")];
    #[cfg(windows)]
    if let Some(dir) = lib.parent() {
        jobs.extend(vc_dll_hash_jobs(dir));
    }
    jobs.push((model.clone(), EXPECTED_MODEL_SHA256, "임베딩 모델"));
    jobs.push((
        tokenizer_path.clone(),
        EXPECTED_TOKENIZER_SHA256,
        "토크나이저",
    ));
    verify_hashes_parallel(&jobs)?;
    let tokenizer = tokenizers::Tokenizer::from_file(&tokenizer_path)
        .map_err(|e| format!("토크나이저 로드 실패: {e}"))?;
    let env = ort::init_from(&lib)
        .map_err(|e| format!("onnxruntime 로드 실패({}): {e}", lib.display()))?
        .build()
        .map_err(|e| format!("onnxruntime 환경 생성 실패: {e}"))?;
    let session = ort::session::Session::builder(&env)
        .map_err(|e| format!("세션 빌더 실패: {e}"))?
        // 분류 1건 추론이라 스레드 1개로 충분하고, 사용자 PC의
        // 다른 작업을 방해하지 않는다(병렬 시험 CPU 경합도 줄인다).
        .with_intra_threads(1)
        .map_err(|e| format!("세션 스레드 설정 실패: {e}"))?
        .commit_from_file(&model)
        .map_err(|e| format!("모델 로드 실패({}): {e}", model.display()))?;
    Ok(Engine {
        tokenizer,
        session: Mutex::new(session),
        _env: env,
    })
}

fn engine() -> Option<&'static Engine> {
    static ENGINE: OnceLock<Option<Engine>> = OnceLock::new();
    ENGINE
        .get_or_init(|| match load_engine() {
            Ok(engine) => Some(engine),
            Err(e) => {
                crate::diag_log(&format!("임베딩 3층 비활성화: {e}"));
                None
            }
        })
        .as_ref()
}

/// 3층이 실제로 동작하는지(모델·런타임 로드 성공 여부).
pub fn is_available() -> bool {
    engine().is_some()
}

/// 긴 입력 토큰 윈도우(0.5.3): 상한을 넘으면 앞부분만 자르지
/// 않고 앞 절반+뒤 절반을 이어 붙인다. 요청 의도는 보통 글
/// 앞(지시)이나 뒤(마지막 질문)에 있어, 한쪽만 보면 긴 문서
/// 뒤의 실제 요청을 놓친다. 첫 토큰(BOS)과 마지막 토큰(EOS)은
/// 유지한다.
fn window_ids(ids: Vec<i64>, max_tokens: usize) -> Vec<i64> {
    if ids.len() <= max_tokens || max_tokens < 4 {
        return ids;
    }
    let body_budget = max_tokens - 2;
    let head = body_budget / 2;
    let tail = body_budget - head;
    let mut out = Vec::with_capacity(max_tokens);
    out.push(ids[0]);
    out.extend_from_slice(&ids[1..1 + head]);
    out.extend_from_slice(&ids[ids.len() - 1 - tail..ids.len() - 1]);
    out.push(EOS_ID);
    out
}

/// 문장들을 배치로 임베딩한다(CLS 풀링 + L2 정규화).
/// 엔진이 없거나 추론이 실패하면 None.
pub fn embed_batch(texts: &[&str]) -> Option<Vec<Vec<f32>>> {
    let engine = engine()?;
    if texts.is_empty() {
        return Some(Vec::new());
    }
    let mut rows: Vec<Vec<i64>> = Vec::with_capacity(texts.len());
    for text in texts {
        let encoding = engine.tokenizer.encode(*text, true).ok()?;
        let ids: Vec<i64> = encoding.get_ids().iter().map(|id| *id as i64).collect();
        let mut ids = window_ids(ids, MAX_TOKENS);
        if ids.is_empty() {
            ids = vec![179_934, EOS_ID];
        }
        rows.push(ids);
    }
    let seq = rows.iter().map(Vec::len).max().unwrap_or(0);
    let batch = rows.len();
    let mut input_ids = ndarray::Array2::<i64>::from_elem((batch, seq), PAD_ID);
    let mut attention = ndarray::Array2::<i64>::zeros((batch, seq));
    for (i, ids) in rows.iter().enumerate() {
        for (j, id) in ids.iter().enumerate() {
            input_ids[[i, j]] = *id;
            attention[[i, j]] = 1;
        }
    }
    let mut session = engine.session.lock().ok()?;
    let outputs = session
        .run(ort::inputs![
            "input_ids" => ort::value::TensorRef::from_array_view(&input_ids).ok()?,
            "attention_mask" => ort::value::TensorRef::from_array_view(&attention).ok()?
        ])
        .ok()?;
    let (shape, data) = outputs[0].try_extract_tensor::<f32>().ok()?;
    // last_hidden_state: [batch, seq, EMBED_DIM]. CLS는 각 행의 첫 토큰.
    if shape.len() != 3 || shape[0] as usize != batch || shape[2] as usize != EMBED_DIM {
        crate::diag_log(&format!("임베딩 출력 형상 예상과 다름: {shape:?}"));
        return None;
    }
    let stride = shape[1] as usize * EMBED_DIM;
    let mut out = Vec::with_capacity(batch);
    for i in 0..batch {
        let cls = &data[i * stride..i * stride + EMBED_DIM];
        let norm = cls.iter().map(|v| (*v as f64).powi(2)).sum::<f64>().sqrt();
        if !norm.is_finite() || norm == 0.0 {
            return None;
        }
        out.push(cls.iter().map(|v| (*v as f64 / norm) as f32).collect());
    }
    Some(out)
}

/// 문장 임베딩(CLS + L2 정규화). 빈 입력·엔진 없음이면 None.
pub fn embed(text: &str) -> Option<Vec<f32>> {
    if text.trim().is_empty() {
        return None;
    }
    embed_batch(&[text])?.into_iter().next()
}

struct FieldEmbeddings {
    code: &'static str,
    centroid: Vec<f32>,
    /// 정규화 전 문장 벡터 합. LOO 측정에서 자기 문장을 빼고
    /// 중심을 다시 구하는 데만 쓴다.
    sum: Vec<f64>,
    sentences: Vec<Vec<f32>>,
}

/// 분야 중심 코사인과 최대문장 코사인의 결합 가중(중심 쪽).
/// 2층(classify_proto FIELD_COSINE_WEIGHT)과 같은 값으로 둔다.
const CENTROID_COSINE_WEIGHT: f64 = 0.85;

struct PrototypeIndex {
    fields: Vec<FieldEmbeddings>,
    build_ms: u128,
    source: &'static str,
    /// 선형 프로브 가중치(사전계산 파일 프로브 구간에서만 온다).
    probe: Option<ProbeWeights>,
}

/// 선형 프로브: 분야별 가중치 행렬(분야 수 × 차원)과 편향.
/// 점수는 `bias[field] + weights[field] · 질의 벡터`다.
struct ProbeWeights {
    bias: Vec<f32>,
    weights: Vec<Vec<f32>>,
}

/// 프로토타입 원본(분야 코드+문장)의 FNV-1a 해시. 사전계산 파일이
/// 현재 프로토타입과 같은 문장으로 만들어졌는지 확인한다.
fn prototypes_hash() -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |bytes: &[u8]| {
        for byte in bytes {
            hash ^= *byte as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    };
    for (code, sentences) in PROTOTYPES {
        mix(code.as_bytes());
        mix(b"\n");
        for sentence in *sentences {
            mix(sentence.as_bytes());
            mix(b"\n");
        }
    }
    hash
}

/// 사전계산 파일 형식: 매직 8바이트 + 차원 u32 + 문장수 u32 +
/// 프로토타입 해시 u64 + f32 행렬(문장수 x 차원, PROTOTYPES 순서).
/// 뒤에 프로브 구간(매직 8바이트 + 분야수 u32 + 차원 u32 +
/// 편향 f32[분야수] + 가중치 f32[분야수 x 차원])이 붙을 수 있다.
const PROTO_MAGIC: &[u8; 8] = b"FAHPRO1\0";
const PROBE_MAGIC: &[u8; 8] = b"FAHPRB1\0";

fn parse_probe_section(bytes: &[u8]) -> Option<ProbeWeights> {
    if bytes.len() < 16 || &bytes[0..8] != PROBE_MAGIC {
        return None;
    }
    let read_u32 = |at: usize| -> Option<usize> {
        Some(u32::from_le_bytes(bytes[at..at + 4].try_into().ok()?) as usize)
    };
    let fields = read_u32(8)?;
    let dim = read_u32(12)?;
    if fields != PROTOTYPES.len() || dim != EMBED_DIM {
        return None;
    }
    if bytes.len() != 16 + (fields + fields * dim) * 4 {
        return None;
    }
    let read_f32 = |index: usize| -> Option<f32> {
        let at = 16 + index * 4;
        let value = f32::from_le_bytes(bytes[at..at + 4].try_into().ok()?);
        value.is_finite().then_some(value)
    };
    let mut bias = Vec::with_capacity(fields);
    for i in 0..fields {
        bias.push(read_f32(i)?);
    }
    let mut weights = Vec::with_capacity(fields);
    for field in 0..fields {
        let mut row = Vec::with_capacity(dim);
        for d in 0..dim {
            row.push(read_f32(fields + field * dim + d)?);
        }
        weights.push(row);
    }
    Some(ProbeWeights { bias, weights })
}

/// 동봉 프로토타입 사전계산 파일의 기대 SHA-256(소문자 hex).
/// 출처: `licenses/MODEL_NOTICE.md`·`tools/fetch_embed_assets.sh`
/// 기록값이며 동봉 파일 실측과 일치함을 확인했다. 파일을
/// 재생성하면 이 상수와 MODEL_NOTICE·fetch 스크립트를 함께
/// 갱신해야 3층이 다시 켜진다(모델·토크나이저와 같은 방식).
const EXPECTED_PROTOTYPE_SHA256: &str =
    "4c49261f8b86f4d68fb02b6449dca3be836edc91c973135e8260289f4deabb55";

/// 사전계산 파일의 기대 정확 길이(바이트). 행렬만 있는 경우와
/// 프로브 구간까지 있는 경우 둘만 허용한다.
fn precomputed_len(with_probe: bool) -> usize {
    let total: usize = PROTOTYPES.iter().map(|(_, s)| s.len()).sum();
    let matrix_end = 24 + total * EMBED_DIM * 4;
    if with_probe {
        matrix_end + 16 + (PROTOTYPES.len() + PROTOTYPES.len() * EMBED_DIM) * 4
    } else {
        matrix_end
    }
}

/// 파일을 최대 `cap + 1`바이트까지만 읽는다. 거대 파일로 교체돼도
/// 전량을 메모리에 올리지 않고, 호출 쪽이 길이 초과로 거부한다.
fn read_file_capped(path: &Path, cap: usize) -> std::io::Result<Vec<u8>> {
    let file = std::fs::File::open(path)?;
    let mut bytes = Vec::new();
    file.take(cap as u64 + 1).read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// 사전계산 파일 바이트를 검증·해석한다. 매직·차원·문장수·
/// 프로토타입 해시가 현재 원본과 같고, 길이가 기대 정확 길이
/// (행렬만 또는 행렬+프로브)이며, 행렬 전 값이 유한할 때만
/// 통과한다. 프로브 구간이 손상됐으면 프로브만 끄고 행렬은 쓴다.
fn parse_precomputed(bytes: &[u8]) -> Option<(Vec<Vec<f32>>, Option<ProbeWeights>)> {
    if bytes.len() != precomputed_len(false) && bytes.len() != precomputed_len(true) {
        return None;
    }
    if &bytes[0..8] != PROTO_MAGIC {
        return None;
    }
    let read_u32 = |at: usize| -> Option<usize> {
        Some(u32::from_le_bytes(bytes[at..at + 4].try_into().ok()?) as usize)
    };
    let dim = read_u32(8)?;
    let count = read_u32(12)?;
    let hash = u64::from_le_bytes(bytes[16..24].try_into().ok()?);
    let total: usize = PROTOTYPES.iter().map(|(_, s)| s.len()).sum();
    if dim != EMBED_DIM || count != total || hash != prototypes_hash() {
        crate::diag_log("프로토타입 사전계산 파일이 현재 원본과 달라 3층 비활성화");
        return None;
    }
    let matrix_end = precomputed_len(false);
    let probe = if bytes.len() > matrix_end {
        parse_probe_section(&bytes[matrix_end..])
    } else {
        None
    };
    let mut vectors = Vec::with_capacity(count);
    for i in 0..count {
        let mut vector = Vec::with_capacity(dim);
        for d in 0..dim {
            let at = 24 + (i * dim + d) * 4;
            let value = f32::from_le_bytes(bytes[at..at + 4].try_into().ok()?);
            if !value.is_finite() {
                return None;
            }
            vector.push(value);
        }
        vectors.push(vector);
    }
    Some((vectors, probe))
}

enum PrecomputedLoad {
    Loaded(Vec<Vec<f32>>, Option<ProbeWeights>),
    /// 파일이 없음: 런타임 계산으로 대체한다(공개 트리 등).
    Missing,
    /// 파일이 있으나 검증 실패: 3층만 비활성화한다.
    Invalid,
}

fn load_precomputed() -> PrecomputedLoad {
    let Some(path) = find_file(&["model/prototype_embeddings.bin", "prototype_embeddings.bin"])
    else {
        return PrecomputedLoad::Missing;
    };
    // 기대 정확 길이+1까지만 읽어 거대 파일의 전량 적재를 막는다.
    let cap = precomputed_len(true);
    let Ok(bytes) = read_file_capped(&path, cap) else {
        crate::diag_log("프로토타입 사전계산 파일 읽기 실패, 3층 비활성화");
        return PrecomputedLoad::Invalid;
    };
    if bytes.len() > cap || sha256_hex(&bytes) != EXPECTED_PROTOTYPE_SHA256 {
        crate::diag_log("프로토타입 사전계산 파일 길이·해시 불일치, 3층 비활성화");
        return PrecomputedLoad::Invalid;
    }
    match parse_precomputed(&bytes) {
        Some((vectors, probe)) => PrecomputedLoad::Loaded(vectors, probe),
        None => PrecomputedLoad::Invalid,
    }
}

fn prototype_index() -> Option<&'static PrototypeIndex> {
    static INDEX: OnceLock<Option<PrototypeIndex>> = OnceLock::new();
    INDEX
        .get_or_init(|| {
            let started = Instant::now();
            let (mut vectors, source, probe) = match load_precomputed() {
                PrecomputedLoad::Loaded(vectors, probe) => {
                    (vectors.into_iter(), "precomputed", probe)
                }
                // 파일이 있는데 손상·변조면 3층만 비활성화한다.
                PrecomputedLoad::Invalid => return None,
                PrecomputedLoad::Missing => {
                    // 패딩 없는 단일 추론으로 질의 경로와 맞춘다.
                    // 런타임 계산 경로에서는 프로브 가중치가 없어
                    // 프로브 점수만 비운다(헤드가 마스크 증강으로
                    // 학습돼 있어 나머지 신호로 순위가 정해진다).
                    let mut all = Vec::new();
                    for (_, sentences) in PROTOTYPES {
                        for sentence in *sentences {
                            all.push(embed(sentence)?);
                        }
                    }
                    (all.into_iter(), "runtime", None)
                }
            };
            let mut fields = Vec::with_capacity(PROTOTYPES.len());
            for (code, sentences) in PROTOTYPES {
                let field_vectors: Vec<Vec<f32>> = vectors.by_ref().take(sentences.len()).collect();
                if field_vectors.len() != sentences.len() {
                    return None;
                }
                let mut centroid = vec![0f64; EMBED_DIM];
                for vector in &field_vectors {
                    for (dim, acc) in centroid.iter_mut().enumerate() {
                        *acc += vector[dim] as f64;
                    }
                }
                let norm = centroid.iter().map(|v| v * v).sum::<f64>().sqrt();
                if !norm.is_finite() || norm == 0.0 {
                    return None;
                }
                let sum = centroid.clone();
                let centroid = centroid.into_iter().map(|v| (v / norm) as f32).collect();
                fields.push(FieldEmbeddings {
                    code,
                    centroid,
                    sum,
                    sentences: field_vectors,
                });
            }
            Some(PrototypeIndex {
                fields,
                build_ms: started.elapsed().as_millis(),
                source,
                probe,
            })
        })
        .as_ref()
}

/// 프로토타입 762문장 사전계산에 걸린 시간(ms). 보고·점검용.
pub fn prototype_build_ms() -> Option<u128> {
    prototype_index().map(|index| index.build_ms)
}

/// 프로토타입 임베딩 출처("precomputed" 사전계산 파일 /
/// "runtime" 시작 시 계산). 보고·점검용.
pub fn prototype_source() -> Option<&'static str> {
    prototype_index().map(|index| index.source)
}

fn cosine(a: &[f32], b: &[f32]) -> f64 {
    a.iter()
        .zip(b.iter())
        .map(|(x, y)| *x as f64 * *y as f64)
        .sum()
}

/// 3층 점수: 분야별 코사인 유사도(중심 0.85·최대 문장 0.15).
/// 순서는 PROTOTYPES(FIELDS) 순서이며, 엔진이 없거나 빈 입력이면
/// 빈 목록이다(그 경우 결합은 1·2층만으로 이뤄진다).
pub fn embedding_scores(prompt: &str) -> Vec<(&'static str, f64)> {
    embedding_and_probe_scores(prompt).0
}

/// 3층 코사인 점수와 선형 프로브 점수를 질의 임베딩 1회로 함께
/// 낸다. 프로브 가중치가 없으면(사전계산 파일 없음·구버전·손상)
/// 프로브 목록만 빈 목록이다.
pub fn embedding_and_probe_scores(
    prompt: &str,
) -> (Vec<(&'static str, f64)>, Vec<(&'static str, f64)>) {
    // classify와 ranked가 같은 입력을 연달아 묻는 경로가 많아
    // 마지막 입력 1건의 점수를 캐시한다(추론 약 25ms 절약).
    type Scores = (Vec<(&'static str, f64)>, Vec<(&'static str, f64)>);
    type ScoreCache = Mutex<Option<(String, Scores)>>;
    static CACHE: ScoreCache = Mutex::new(None);
    if let Ok(cache) = CACHE.lock() {
        if let Some((cached_prompt, scores)) = cache.as_ref() {
            if cached_prompt == prompt {
                return scores.clone();
            }
        }
    }
    let scores = embedding_and_probe_scores_uncached(prompt);
    if let Ok(mut cache) = CACHE.lock() {
        *cache = Some((prompt.to_string(), scores.clone()));
    }
    scores
}

fn embedding_and_probe_scores_uncached(
    prompt: &str,
) -> (Vec<(&'static str, f64)>, Vec<(&'static str, f64)>) {
    let (Some(query), Some(index)) = (embed(prompt), prototype_index()) else {
        return (Vec::new(), Vec::new());
    };
    let embed_scores = embedding_scores_for_query(&query, index, None);
    let probe_scores = match &index.probe {
        Some(probe) => index
            .fields
            .iter()
            .enumerate()
            .map(|(field, field_embeddings)| {
                let score = probe.bias[field] as f64
                    + probe.weights[field]
                        .iter()
                        .zip(query.iter())
                        .map(|(weight, value)| *weight as f64 * *value as f64)
                        .sum::<f64>();
                (field_embeddings.code, score)
            })
            .collect(),
        None => Vec::new(),
    };
    (embed_scores, probe_scores)
}

/// 프로브 가중치 동봉 여부(보고·점검용).
pub fn probe_available() -> bool {
    prototype_index().is_some_and(|index| index.probe.is_some())
}

/// 학습 하네스용: 프로토타입 문장 벡터 전체(PROTOTYPES 순서).
#[cfg(test)]
pub(crate) fn prototype_vectors() -> Option<Vec<Vec<f32>>> {
    let index = prototype_index()?;
    Some(
        index
            .fields
            .iter()
            .flat_map(|field| field.sentences.iter().cloned())
            .collect(),
    )
}

/// 학습 하네스용: 사전계산 파일의 프로토타입 행렬 구간은 그대로
/// 두고 프로브 구간을 교체해 다시 쓴다. 행렬이 현재 프로토타입과
/// 다르면 쓰지 않고 오류를 돌려준다.
#[cfg(test)]
pub(crate) fn write_probe_section(bias: &[f32], weights: &[Vec<f32>]) -> Result<usize, String> {
    if bias.len() != PROTOTYPES.len()
        || weights.len() != PROTOTYPES.len()
        || weights.iter().any(|row| row.len() != EMBED_DIM)
    {
        return Err("프로브 가중치 모양이 분야 수·차원과 다름".to_string());
    }
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("resources/model/prototype_embeddings.bin");
    let bytes = std::fs::read(&path).map_err(|e| format!("사전계산 파일 읽기 실패: {e}"))?;
    let total: usize = PROTOTYPES.iter().map(|(_, s)| s.len()).sum();
    let matrix_end = 24 + total * EMBED_DIM * 4;
    if bytes.len() < matrix_end
        || &bytes[0..8] != PROTO_MAGIC
        || u64::from_le_bytes(bytes[16..24].try_into().map_err(|_| "해시 구간 손상")?)
            != prototypes_hash()
    {
        return Err("사전계산 파일이 현재 프로토타입과 다름".to_string());
    }
    let mut out = bytes[..matrix_end].to_vec();
    out.extend_from_slice(PROBE_MAGIC);
    out.extend_from_slice(&(PROTOTYPES.len() as u32).to_le_bytes());
    out.extend_from_slice(&(EMBED_DIM as u32).to_le_bytes());
    for value in bias {
        out.extend_from_slice(&value.to_le_bytes());
    }
    for row in weights {
        for value in row {
            out.extend_from_slice(&value.to_le_bytes());
        }
    }
    let written = out.len();
    std::fs::write(&path, &out).map_err(|e| format!("사전계산 파일 쓰기 실패: {e}"))?;
    Ok(written)
}

/// LOO 측정용: 지정한 예시문장 1개를 중심·최대문장에서 빼고
/// 점수를 낸다. 캐시를 거치지 않는다(같은 입력이라도 제외
/// 대상이 다를 수 있다).
#[allow(dead_code)]
pub(crate) fn embedding_scores_excluding(
    prompt: &str,
    exclude: Option<(&str, usize)>,
) -> Vec<(&'static str, f64)> {
    let (Some(query), Some(index)) = (embed(prompt), prototype_index()) else {
        return Vec::new();
    };
    embedding_scores_for_query(&query, index, exclude)
}

fn embedding_scores_for_query(
    query: &[f32],
    index: &PrototypeIndex,
    exclude: Option<(&str, usize)>,
) -> Vec<(&'static str, f64)> {
    index
        .fields
        .iter()
        .map(|field| {
            let excluded = exclude
                .filter(|(code, _)| *code == field.code)
                .map(|(_, i)| i);
            let centroid = match excluded.and_then(|i| field.sentences.get(i)) {
                None => cosine(&query, &field.centroid),
                Some(own) => {
                    let rest: Vec<f64> = field
                        .sum
                        .iter()
                        .zip(own.iter())
                        .map(|(total, value)| total - *value as f64)
                        .collect();
                    let norm = rest.iter().map(|v| v * v).sum::<f64>().sqrt();
                    if norm == 0.0 {
                        0.0
                    } else {
                        query
                            .iter()
                            .zip(rest.iter())
                            .map(|(q, r)| *q as f64 * r / norm)
                            .sum()
                    }
                }
            };
            let best_sentence = field
                .sentences
                .iter()
                .enumerate()
                .filter(|(i, _)| Some(*i) != excluded)
                .map(|(_, sentence)| cosine(&query, sentence))
                .fold(f64::NEG_INFINITY, f64::max);
            (
                field.code,
                CENTROID_COSINE_WEIGHT * centroid + (1.0 - CENTROID_COSINE_WEIGHT) * best_sentence,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// DT2: pid 고정 temp 이름 충돌 방지(pid+나노초+순번).
    fn unique_test_dir(label: &str) -> std::path::PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let seq = SEQ.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!(
            "freeaihub-embed-{label}-{}-{nanos}-{seq}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// DT2: 환경변수 변이 직렬 잠금. env는 프로세스 전역이라 병렬
    /// 시험이 서로의 변이를 보면 안 된다. 가드는 이전 값을 복원한다
    /// (패닉 시에도 Drop으로 복원).
    static ENV_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    struct EnvGuard {
        _lock: std::sync::MutexGuard<'static, ()>,
        saved: Vec<(&'static str, Option<std::ffi::OsString>)>,
    }

    impl EnvGuard {
        fn set(vars: &[(&'static str, &std::path::Path)]) -> Self {
            let lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            let saved = vars
                .iter()
                .map(|(name, _)| (*name, std::env::var_os(name)))
                .collect();
            for (name, value) in vars {
                std::env::set_var(name, value);
            }
            EnvGuard { _lock: lock, saved }
        }

        fn lock_only() -> Self {
            let lock = ENV_LOCK.lock().unwrap_or_else(|e| e.into_inner());
            EnvGuard {
                _lock: lock,
                saved: Vec::new(),
            }
        }
    }

    impl Drop for EnvGuard {
        fn drop(&mut self) {
            for (name, value) in &self.saved {
                match value {
                    Some(value) => std::env::set_var(name, value),
                    None => std::env::remove_var(name),
                }
            }
        }
    }

    /// 동봉 자산이 없는 클론(공개본·CI)에서만 시험을 건너뛴다. 빠진
    /// 파일이 없으면 항상 false라, 자산이 있는 트리에서는 로드 실패·
    /// 해시 불일치가 그대로 시험 실패로 드러난다. 시험 출력 캡처에
    /// 가려지지 않게 stderr에 직접 쓴다.
    fn skip_without_assets(test: &str, files: &[(&str, Option<PathBuf>)]) -> bool {
        use std::io::Write;
        let missing: Vec<&str> = files
            .iter()
            .filter(|(_, path)| path.is_none())
            .map(|(name, _)| *name)
            .collect();
        if missing.is_empty() {
            return false;
        }
        let _ = writeln!(
            std::io::stderr(),
            "건너뜀 {test}: 자산 없음({}). app/tools/fetch_embed_assets.sh로 받으면 실행됩니다.",
            missing.join(", ")
        );
        true
    }

    /// 3층 엔진 로드에 필요한 자산(load_engine과 같은 탐색).
    fn engine_assets() -> [(&'static str, Option<PathBuf>); 3] {
        [
            ("onnxruntime 라이브러리", ort_lib_path()),
            (
                MODEL_FILE,
                find_file(&[&format!("model/{MODEL_FILE}"), MODEL_FILE]),
            ),
            (
                TOKENIZER_FILE,
                find_file(&[&format!("model/{TOKENIZER_FILE}"), TOKENIZER_FILE]),
            ),
        ]
    }

    #[test]
    fn skip_only_when_an_asset_is_missing() {
        let here = Some(PathBuf::from("x"));
        assert!(!skip_without_assets("자체 시험", &[]));
        assert!(!skip_without_assets("자체 시험", &[("a", here.clone())]));
        assert!(skip_without_assets(
            "자체 시험",
            &[("a", here), ("b", None)]
        ));
    }

    #[test]
    fn engine_loads_and_prototypes_build() {
        if skip_without_assets("engine_loads_and_prototypes_build", &engine_assets()) {
            return;
        }
        assert!(is_available(), "모델·런타임 로드 실패");
        let ms = prototype_build_ms().expect("프로토타입 사전계산");
        eprintln!("프로토타입 762문장 사전계산: {ms}ms");
    }

    #[test]
    fn embedding_similarity_orders_related_first() {
        if skip_without_assets(
            "embedding_similarity_orders_related_first",
            &engine_assets(),
        ) {
            return;
        }
        let scores = embedding_scores("블로그에 올릴 글 제목을 추천해줘");
        assert_eq!(scores.len(), 24);
        let best = scores
            .iter()
            .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
            .unwrap();
        assert_eq!(best.0, "writing:blog", "{scores:?}");
        assert!(embedding_scores("   ").is_empty());
        assert!(embed("").is_none());
    }

    #[test]
    fn embedding_is_unit_norm_and_deterministic() {
        if skip_without_assets("embedding_is_unit_norm_and_deterministic", &engine_assets()) {
            return;
        }
        let a = embed("게임 밸런스 기획해줘").unwrap();
        let b = embed("게임 밸런스 기획해줘").unwrap();
        assert_eq!(a.len(), EMBED_DIM);
        let norm: f32 = a.iter().map(|v| v * v).sum::<f32>().sqrt();
        assert!((norm - 1.0).abs() < 1e-5, "{norm}");
        assert_eq!(a, b);
        // 관련 문장이 무관한 문장보다 가깝다.
        let related = embed("게임 난이도 곡선을 설계해줘").unwrap();
        let unrelated = embed("된장찌개 끓이는 법 알려줘").unwrap();
        assert!(cosine(&a, &related) > cosine(&a, &unrelated));
    }

    #[test]
    fn batch_matches_single() {
        if skip_without_assets("batch_matches_single", &engine_assets()) {
            return;
        }
        let texts = ["블로그 제목 추천해줘", "확률 계산해줘", "영어로 번역해줘"];
        let batch = embed_batch(&texts).unwrap();
        for (text, vector) in texts.iter().zip(batch.iter()) {
            let single = embed(text).unwrap();
            let sim = cosine(vector, &single);
            // 패딩이 CLS를 흔드는 양자화 그래프라 배치 결과는 단일
            // 추론과 완전히 같지 않다(실측 0.96~0.98). 그래서 실제
            // 분류 경로는 단일 추론만 쓴다.
            assert!(sim > 0.95, "{text}: {sim}");
        }
    }

    #[test]
    fn sha256_matches_known_vectors() {
        // FIPS 180-4 표준 벡터. 자체 구현을 sha2 크레이트로
        // 교체한 뒤에도 같은 값이 나와야 한다(고정 해시 대조 유지).
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        // 블록 경계를 넘는 긴 입력(100만 바이트 'a').
        assert_eq!(
            sha256_hex(&vec![b'a'; 1_000_000]),
            "cdc76e5c9914fb9281a1c7e284d73e67f1809a48a497200e046d39ccc7112cd0"
        );
    }

    #[test]
    fn bundled_ort_lib_matches_pinned_hash() {
        // DT2: env 변이 시험과 직렬화(경로 해석이 env에 흔들리지 않게).
        let _env = EnvGuard::lock_only();
        let Some(lib) = ort_lib_path() else {
            skip_without_assets(
                "bundled_ort_lib_matches_pinned_hash",
                &[("onnxruntime 라이브러리", None)],
            );
            return;
        };
        verify_ort_lib(&lib, EXPECTED_ORT_LIB_SHA256)
            .unwrap_or_else(|e| panic!("동봉 라이브러리 해시 대조 실패: {e}"));
    }

    #[test]
    fn bundled_model_tokenizer_vc_match_pinned_hashes() {
        // 0.6.2 L2: 동봉 모델·토크나이저·VC DLL 10종이 고정
        // 해시 상수와 일치해야 한다(상수 오타·파일 교체 감지).
        // 파일마다 따로 본다: 있는 파일은 반드시 대조하고, 없는
        // 파일만 건너뛴다.
        let mut targets = vec![
            (
                MODEL_FILE,
                find_file(&[&format!("model/{MODEL_FILE}"), MODEL_FILE]),
                EXPECTED_MODEL_SHA256,
                "임베딩 모델",
            ),
            (
                TOKENIZER_FILE,
                find_file(&[&format!("model/{TOKENIZER_FILE}"), TOKENIZER_FILE]),
                EXPECTED_TOKENIZER_SHA256,
                "토크나이저",
            ),
        ];
        for &(name, expected) in EXPECTED_VC_DLL_SHA256 {
            targets.push((
                name,
                find_file(&[&format!("runtime/{name}"), name]),
                expected,
                "VC 런타임 DLL",
            ));
        }
        for (name, path, expected, label) in targets {
            match path {
                Some(path) => verify_file_hash(&path, expected, label)
                    .unwrap_or_else(|e| panic!("{name}: {e}")),
                None => {
                    skip_without_assets(
                        "bundled_model_tokenizer_vc_match_pinned_hashes",
                        &[(name, None)],
                    );
                }
            }
        }
    }

    #[test]
    fn tampered_ort_lib_is_rejected() {
        let dir = unique_test_dir("tampered");
        let fake = dir.join("onnxruntime.dll");
        std::fs::write(&fake, b"not the real onnxruntime").unwrap();
        let err = verify_ort_lib(&fake, EXPECTED_ORT_LIB_SHA256)
            .expect_err("변조된 라이브러리는 거부돼야 한다");
        assert!(err.contains("해시 불일치"), "{err}");
        // 기대 해시가 실제와 같으면 통과한다(대조 로직 자체 확인).
        let actual = sha256_file_hex(&fake).unwrap();
        verify_ort_lib(&fake, &actual).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn parallel_hash_verify_keeps_first_error_order() {
        // 병렬 검증(BA2)도 직렬과 같은 첫 오류를 돌려주고,
        // 전부 맞으면 통과한다.
        let dir = unique_test_dir("parallel");
        let a = dir.join("a.bin");
        let b = dir.join("b.bin");
        std::fs::write(&a, b"alpha").unwrap();
        std::fs::write(&b, b"beta").unwrap();
        let hash_a = sha256_file_hex(&a).unwrap();
        let hash_b = sha256_file_hex(&b).unwrap();
        verify_hashes_parallel(&[
            (a.clone(), hash_a.as_str(), "첫째"),
            (b.clone(), hash_b.as_str(), "둘째"),
        ])
        .unwrap();
        let err = verify_hashes_parallel(&[
            (a.clone(), hash_b.as_str(), "첫째"),
            (b.clone(), hash_a.as_str(), "둘째"),
        ])
        .expect_err("둘 다 틀리면 첫 오류");
        assert!(err.starts_with("첫째 해시 불일치"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn env_vars_cannot_redirect_ort_lib() {
        let dir = unique_test_dir("env");
        let fake = dir.join("onnxruntime.dll");
        std::fs::write(&fake, b"evil").unwrap();
        // DT2: 직렬 잠금+이전 값 복원 가드 안에서만 env를 바꾼다.
        let (resolved, roots) = {
            let _env = EnvGuard::set(&[
                ("FREEAIHUB_ORT_LIB", fake.as_path()),
                ("FREEAIHUB_RESOURCE_DIR", dir.as_path()),
            ]);
            (ort_lib_path(), resource_roots())
        };
        let _ = std::fs::remove_dir_all(&dir);
        assert_ne!(resolved.as_deref(), Some(fake.as_path()));
        assert!(
            !roots.iter().any(|root| root == &dir),
            "환경변수 폴더가 루트에 들어가면 안 된다: {roots:?}"
        );
        // 해석된 경로는 고정 루트 아래여야 한다. 동봉 라이브러리가 없는
        // 클론에서는 가짜 경로로 새지 않았는지만 위에서 확인한다.
        if let Some(resolved) = resolved {
            assert!(
                roots.iter().any(|root| resolved.starts_with(root)),
                "{resolved:?} not under {roots:?}"
            );
        }
    }

    /// 프로토타입 사전계산 파일 생성(수동 실행 전용).
    /// 프로토타입 문장을 고치면 이 시험을 다시 돌려 파일을 갱신한다:
    /// `cargo test --lib write_prototype_embeddings -- --ignored`
    #[test]
    #[ignore = "수동 생성 전용: 임베딩 자산 필요, prototype_embeddings.bin 재생성 시에만 실행"]
    fn write_prototype_embeddings() {
        let mut vectors = Vec::new();
        for (_, sentences) in PROTOTYPES {
            for sentence in *sentences {
                vectors.push(embed(sentence).expect("프로토타입 임베딩"));
            }
        }
        let mut bytes = Vec::new();
        bytes.extend_from_slice(PROTO_MAGIC);
        bytes.extend_from_slice(&(EMBED_DIM as u32).to_le_bytes());
        bytes.extend_from_slice(&(vectors.len() as u32).to_le_bytes());
        bytes.extend_from_slice(&prototypes_hash().to_le_bytes());
        for vector in &vectors {
            for value in vector {
                bytes.extend_from_slice(&value.to_le_bytes());
            }
        }
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("resources/model/prototype_embeddings.bin");
        // 기존 파일의 프로브 구간은 그대로 이어 붙인다(프로토타입이
        // 바뀌면 프로브 재학습이 필요하지만, 구간을 조용히 버리지는
        // 않는다).
        if let Ok(old) = std::fs::read(&path) {
            let old_matrix_end = 24 + vectors.len() * EMBED_DIM * 4;
            if old.len() > old_matrix_end && parse_probe_section(&old[old_matrix_end..]).is_some() {
                bytes.extend_from_slice(&old[old_matrix_end..]);
            }
        }
        std::fs::write(&path, &bytes).expect("사전계산 파일 쓰기");
        eprintln!(
            "{}문장, {}바이트 -> {}",
            vectors.len(),
            bytes.len(),
            path.display()
        );
    }

    #[test]
    #[ignore = "진단 전용: 임베딩 자산 필요, 배치 효과 수동 측정 시에만 실행"]
    fn diag_batch_effect() {
        let a = "블로그 제목 추천해줘";
        let single = embed(a).unwrap();
        for texts in [
            vec![a, a],
            vec![a, "확률 계산해줘"],
            vec![a, "아주 긴 문장입니다 ".repeat(30).leak() as &str],
        ] {
            let batch = embed_batch(&texts).unwrap();
            eprintln!(
                "batch {:?} sim={:.6}",
                texts.iter().map(|t| t.chars().count()).collect::<Vec<_>>(),
                cosine(&batch[0], &single)
            );
        }
        for text in [
            "안녕, 오늘 기분 어때?",
            "고마워",
            "알려줘",
            "그냥 만들어줘",
            "블로그 제목 추천해줘",
            "확률 계산해줘",
            "된장찌개 끓이는 법 알려줘",
        ] {
            let scores = embedding_scores(text);
            let best = scores
                .iter()
                .max_by(|a, b| a.1.partial_cmp(&b.1).unwrap())
                .unwrap();
            eprintln!("TOP {text} -> {} {:.3}", best.0, best.1);
        }
        let t = std::time::Instant::now();
        for _ in 0..20 {
            embed("블로그에 올릴 글 제목을 추천해줘").unwrap();
        }
        eprintln!("단일 추론 평균: {:?}/회", t.elapsed() / 20);
    }

    #[test]
    fn probe_section_roundtrip_and_rejects_damage() {
        let fields = PROTOTYPES.len();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(PROBE_MAGIC);
        bytes.extend_from_slice(&(fields as u32).to_le_bytes());
        bytes.extend_from_slice(&(EMBED_DIM as u32).to_le_bytes());
        for i in 0..fields {
            bytes.extend_from_slice(&(i as f32 * 0.01).to_le_bytes());
        }
        for i in 0..fields * EMBED_DIM {
            bytes.extend_from_slice(&((i % 7) as f32 * 0.001).to_le_bytes());
        }
        let probe = parse_probe_section(&bytes).expect("정상 구간");
        assert_eq!(probe.bias.len(), fields);
        assert_eq!(probe.weights.len(), fields);
        assert_eq!(probe.weights[0].len(), EMBED_DIM);
        assert!(
            parse_probe_section(&bytes[..bytes.len() - 4]).is_none(),
            "절단 거부"
        );
        let mut damaged = bytes.clone();
        damaged[0] = b'X';
        assert!(parse_probe_section(&damaged).is_none(), "매직 손상 거부");
        let mut nan = bytes;
        nan[16..20].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(parse_probe_section(&nan).is_none(), "NaN 거부");
    }

    fn synthetic_precomputed(matrix_value: f32, with_probe: bool) -> Vec<u8> {
        let total: usize = PROTOTYPES.iter().map(|(_, s)| s.len()).sum();
        let mut bytes = Vec::new();
        bytes.extend_from_slice(PROTO_MAGIC);
        bytes.extend_from_slice(&(EMBED_DIM as u32).to_le_bytes());
        bytes.extend_from_slice(&(total as u32).to_le_bytes());
        bytes.extend_from_slice(&prototypes_hash().to_le_bytes());
        for _ in 0..total * EMBED_DIM {
            bytes.extend_from_slice(&matrix_value.to_le_bytes());
        }
        if with_probe {
            bytes.extend_from_slice(PROBE_MAGIC);
            bytes.extend_from_slice(&(PROTOTYPES.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&(EMBED_DIM as u32).to_le_bytes());
            for _ in 0..PROTOTYPES.len() + PROTOTYPES.len() * EMBED_DIM {
                bytes.extend_from_slice(&0.001f32.to_le_bytes());
            }
        }
        bytes
    }

    #[test]
    fn precomputed_parse_accepts_exact_lengths_and_values() {
        let total: usize = PROTOTYPES.iter().map(|(_, s)| s.len()).sum();
        for with_probe in [false, true] {
            let bytes = synthetic_precomputed(0.25, with_probe);
            assert_eq!(bytes.len(), precomputed_len(with_probe));
            let (vectors, probe) = parse_precomputed(&bytes).expect("정상 파일");
            assert_eq!(vectors.len(), total);
            assert!(vectors.iter().all(|v| v.len() == EMBED_DIM));
            // 정상 파일 값은 그대로다(점수 불변의 근거).
            assert!(vectors.iter().flatten().all(|v| *v == 0.25));
            assert_eq!(probe.is_some(), with_probe);
        }
    }

    #[test]
    fn precomputed_parse_rejects_giant_truncated_and_non_finite() {
        let valid = synthetic_precomputed(0.25, true);
        let mut giant = valid.clone();
        giant.push(0);
        assert!(parse_precomputed(&giant).is_none(), "초과 길이 거부");
        assert!(
            parse_precomputed(&valid[..valid.len() - 4]).is_none(),
            "절단 거부"
        );
        assert!(parse_precomputed(&[]).is_none(), "빈 파일 거부");
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let bytes = synthetic_precomputed(bad, false);
            assert!(parse_precomputed(&bytes).is_none(), "{bad} 거부");
        }
        // 행렬 한 값만 NaN이어도 거부한다.
        let mut one_nan = synthetic_precomputed(0.25, false);
        one_nan[24..28].copy_from_slice(&f32::NAN.to_le_bytes());
        assert!(parse_precomputed(&one_nan).is_none(), "단일 NaN 거부");
    }

    #[test]
    fn read_file_capped_never_reads_beyond_cap_plus_one() {
        let dir = unique_test_dir("cap");
        let path = dir.join("prototype_embeddings.bin");
        std::fs::write(&path, vec![7u8; 1_000_000]).unwrap();
        let bytes = read_file_capped(&path, 1024).unwrap();
        assert_eq!(bytes.len(), 1025, "상한+1까지만 읽어 초과를 감지");
        std::fs::write(&path, b"small").unwrap();
        assert_eq!(read_file_capped(&path, 1024).unwrap(), b"small");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bundled_prototype_matches_pinned_hash_when_present() {
        // 공개 트리처럼 파일이 없으면 런타임 계산 경로라 건너뛴다.
        // 동봉돼 있으면 고정 해시·기대 정확 길이와 일치해야 한다.
        let Some(path) = find_file(&["model/prototype_embeddings.bin", "prototype_embeddings.bin"])
        else {
            return;
        };
        verify_file_hash(&path, EXPECTED_PROTOTYPE_SHA256, "프로토타입 사전계산").unwrap();
        let bytes = read_file_capped(&path, precomputed_len(true)).unwrap();
        assert_eq!(bytes.len(), precomputed_len(true));
        let (vectors, probe) = parse_precomputed(&bytes).expect("동봉 파일 해석");
        let total: usize = PROTOTYPES.iter().map(|(_, s)| s.len()).sum();
        assert_eq!(vectors.len(), total);
        assert!(probe.is_some(), "동봉 파일에는 프로브 구간이 있다");
    }

    #[test]
    fn window_ids_merges_head_and_tail() {
        // 상한 이하 그대로, 초과하면 BOS+앞 절반+뒤 절반+EOS.
        assert_eq!(window_ids(vec![1, 2, 3], 512), vec![1, 2, 3]);
        let ids: Vec<i64> = (0..1000).collect();
        let windowed = window_ids(ids, 512);
        assert_eq!(windowed.len(), 512);
        assert_eq!(windowed[0], 0, "BOS 유지");
        assert_eq!(windowed[1], 1, "앞부분 유지");
        assert_eq!(windowed[255], 255);
        assert_eq!(windowed[256], 744, "뒤부분 시작");
        assert_eq!(windowed[510], 998, "뒤부분 끝(EOS 앞)");
        assert_eq!(windowed[511], EOS_ID, "EOS 유지");
    }

    #[test]
    fn telemetry_disabled_before_dll_load() {
        if skip_without_assets("telemetry_disabled_before_dll_load", &engine_assets()) {
            return;
        }
        assert!(is_available(), "모델·런타임 로드 실패");
        assert_eq!(
            std::env::var("ORT_DISABLE_TELEMETRY").as_deref(),
            Ok("1"),
            "DLL 로드 전에 텔레메트리 비활성화가 설정돼야 한다"
        );
    }

    #[test]
    fn long_input_is_truncated_not_fatal() {
        if skip_without_assets("long_input_is_truncated_not_fatal", &engine_assets()) {
            return;
        }
        let long = "긴 문서 내용입니다. ".repeat(2000);
        let vector = embed(&long).expect("긴 입력 임베딩");
        assert_eq!(vector.len(), EMBED_DIM);
    }
}
