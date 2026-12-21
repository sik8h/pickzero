//! 민감정보 감지 순수 로직(2단계 레인C).
//!
//! 프롬프트를 외부 업체로 보내기 전 경고하기 위한 감지기다.
//! 반환값은 종류·라벨·개수뿐이며, 원문·위치·일부 조각도 돌려주지 않는다.
//! 개수는 겹치지 않는 탐지 건수이며, 같은 비밀을 여러 패턴이 겹쳐 잡으면
//! 한 건으로 센다(종류 안 중복 제거).
//! 정규식 크레이트 없이 바이트 스캔으로 구현했고, 오탐 방지를 위해
//! 형식 검증(날짜·성별자리·Luhn·접두사+길이+문자 구성)을 함께 본다.
//! 감지는 경고용 휴리스틱이라 완전한 차단을 보장하지 않는다.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SensitiveKind {
    ApiKey,
    PrivateKey,
    Password,
    Jwt,
    /// 주민등록번호(외국인등록번호 포함) 형식.
    ResidentRegistrationNumber,
    Phone,
    Card,
    Email,
}

impl SensitiveKind {
    pub fn code(self) -> &'static str {
        match self {
            SensitiveKind::ApiKey => "api_key",
            SensitiveKind::PrivateKey => "private_key",
            SensitiveKind::Password => "password",
            SensitiveKind::Jwt => "jwt",
            SensitiveKind::ResidentRegistrationNumber => "resident_registration_number",
            SensitiveKind::Phone => "phone",
            SensitiveKind::Card => "card",
            SensitiveKind::Email => "email",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SensitiveKind::ApiKey => "API 키",
            SensitiveKind::PrivateKey => "개인키",
            SensitiveKind::Password => "비밀번호로 보이는 내용",
            SensitiveKind::Jwt => "JWT 토큰",
            SensitiveKind::ResidentRegistrationNumber => "주민등록번호 형식",
            SensitiveKind::Phone => "전화번호",
            SensitiveKind::Card => "카드번호",
            SensitiveKind::Email => "이메일 주소",
        }
    }
}

/// 감지 결과 1건(종류 단위). 원문 정보는 담지 않고 개수만 담는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    pub kind: SensitiveKind,
    pub label: &'static str,
    /// 겹치지 않는 탐지 건수(1 이상).
    pub count: usize,
}

type CountFn = fn(&[u8]) -> usize;

/// 고정 순서 검사 목록. `detect`와 `has_sensitive`가 공유한다.
/// 탐지 범위는 이 8종뿐이며, 계좌번호·주소·여권번호 등은 대상이 아니다.
const CHECKS: [(SensitiveKind, CountFn); 8] = [
    (SensitiveKind::ApiKey, count_api_key),
    (SensitiveKind::PrivateKey, count_private_key),
    (SensitiveKind::Password, count_password_assignment),
    (SensitiveKind::Jwt, count_jwt),
    (
        SensitiveKind::ResidentRegistrationNumber,
        count_resident_registration_number,
    ),
    (SensitiveKind::Phone, count_phone),
    (SensitiveKind::Card, count_card),
    (SensitiveKind::Email, count_email),
];

/// 텍스트에서 민감정보 종류와 개수를 찾는다. 같은 종류는 한 번만,
/// 고정 순서(API 키 → 개인키 → 비밀번호 → JWT → 주민등록번호 →
/// 전화번호 → 카드번호 → 이메일)로 반환한다.
/// 표기 변형 정규화(AJ2+BH2): 전각 ASCII·전각 공백·각종 대시·곡선
/// 따옴표를 ASCII로 접고, 제로폭·양방향 제어 등 서식 문자를 제거한다.
/// 탐지 전용 사본이며 원문은 바꾸지 않는다. "ｓｋ－…"·"010．0000．0000"·
/// 제로폭을 끼운 "pass\u{200b}word=…" 같은 우회 표기를 같은 형태로 본다.
fn normalize_for_detection(text: &str) -> String {
    // EP2 결함1: redaction(error::normalize_encoded)과 같은 인코딩
    // 정규화를 공유한다. 퍼센트·HTML 엔티티·유니코드 이스케이프·
    // 결합문자·수학 영숫자·동형문자·태그문자(Cf)를 먼저 풀지 않으면
    // 인코딩한 비밀만 무경고로 전송되는 비대칭이 생긴다.
    let decoded = crate::error::normalize_encoded(text);
    let mut out = String::with_capacity(decoded.len());
    for c in decoded.chars() {
        match c {
            '\u{ff01}'..='\u{ff5e}' => {
                out.push(char::from_u32(c as u32 - 0xfee0).unwrap_or(c));
            }
            '\u{00a0}'
            | '\u{0085}'
            | '\u{1680}'
            | '\u{2000}'..='\u{200a}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{202f}'
            | '\u{205f}'
            | '\u{3000}' => out.push(' '),
            // Pd(대시 구두점) 전수 + 마이너스·작은 대시 변형.
            '\u{058a}'
            | '\u{05be}'
            | '\u{1400}'
            | '\u{1806}'
            | '\u{2010}'..='\u{2015}'
            | '\u{2212}'
            | '\u{2e17}'
            | '\u{2e1a}'
            | '\u{2e3a}'
            | '\u{2e3b}'
            | '\u{2e40}'
            | '\u{301c}'
            | '\u{3030}'
            | '\u{30a0}'
            | '\u{fe31}'
            | '\u{fe32}'
            | '\u{fe58}'
            | '\u{fe63}' => out.push('-'),
            '\u{2018}' | '\u{2019}' | '\u{201a}' | '\u{201b}' => out.push('\''),
            '\u{201c}' | '\u{201d}' | '\u{201e}' | '\u{201f}' => out.push('"'),
            // 콜론 변형 표(EP2 결함17과 같은 집합).
            '\u{02d0}' | '\u{2982}' | '\u{a789}' | '\u{2236}' | '\u{fe13}' | '\u{fe55}'
            | '\u{02f8}' | '\u{205a}' | '\u{16ec}' => out.push(':'),
            _ if crate::error::is_format_char(c) || crate::error::is_combining_mark(c) => {}
            _ => out.push(c),
        }
    }
    out
}

pub fn detect(text: &str) -> Vec<Finding> {
    let normalized = normalize_for_detection(text);
    let mut counts = detect_counts(normalized.as_bytes());
    // EP2 결함1: base64로 감싼 비밀도 경고한다. 토큰을 풀어 안쪽이
    // 탐지될 때만 종류별로 더하며, 안쪽 검사는 base64를 다시 풀지
    // 않는다(이중 감싸기는 고지 한계로 남긴다).
    for (i, extra) in base64_contained_counts(normalized.as_bytes())
        .into_iter()
        .enumerate()
    {
        counts[i] += extra;
    }
    CHECKS
        .into_iter()
        .enumerate()
        .filter_map(|(i, (kind, _))| {
            (counts[i] > 0).then_some(Finding {
                kind,
                label: kind.label(),
                count: counts[i],
            })
        })
        .collect()
}

fn detect_counts(bytes: &[u8]) -> [usize; 8] {
    let mut counts = [0usize; 8];
    for (i, (_, count)) in CHECKS.into_iter().enumerate() {
        counts[i] = count(bytes);
    }
    counts
}

/// base64/base64url 토큰을 풀어 안쪽 탐지 건수를 종류별로 센다.
/// 오탐 가드: 길이 24~8192, 대·소문자·숫자 혼합 또는 패딩·+/ 포함,
/// 풀린 본문이 인쇄 가능한 UTF-8이고 안쪽 탐지가 있을 때만 센다.
fn base64_contained_counts(bytes: &[u8]) -> [usize; 8] {
    let mut counts = [0usize; 8];
    let is_b64 = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_' | b'=');
    let mut start = 0;
    while start < bytes.len() {
        if !is_b64(bytes[start]) {
            start += 1;
            continue;
        }
        let mut end = start;
        while end < bytes.len() && is_b64(bytes[end]) {
            end += 1;
        }
        let token = &bytes[start..end];
        start = end;
        if let Some(inner) = base64_token_inner_counts(token) {
            for i in 0..8 {
                counts[i] += inner[i];
            }
        }
    }
    counts
}

/// base64 토큰 1개의 안쪽 탐지 건수. 가드에 걸리거나 안쪽 탐지가
/// 없으면 None이다. redaction(error.rs)이 탐지된 단일 base64를
/// 마스킹할 때도 같은 판정을 쓴다(EV2 결함5). 안쪽 검사는
/// base64를 다시 풀지 않는다(이중 감싸기는 고지 한계).
pub(crate) fn base64_token_contains_sensitive(token: &[u8]) -> bool {
    base64_token_inner_counts(token).is_some()
}

fn base64_token_inner_counts(token: &[u8]) -> Option<[usize; 8]> {
    if !(24..=8192).contains(&token.len()) {
        return None;
    }
    let padding = token.iter().rev().take_while(|b| **b == b'=').count();
    if padding > 2 {
        return None;
    }
    let core = &token[..token.len() - padding];
    if core.len() % 4 == 1 || core.contains(&b'=') {
        return None;
    }
    let mixed = core.iter().any(|b| b.is_ascii_uppercase())
        && core.iter().any(|b| b.is_ascii_lowercase())
        && core.iter().any(|b| b.is_ascii_digit());
    let marked = padding > 0 || core.iter().any(|b| matches!(b, b'+' | b'/'));
    if !mixed && !marked {
        return None;
    }
    let decoded = decode_base64(core)?;
    let text = std::str::from_utf8(&decoded).ok()?;
    if text
        .chars()
        .any(|c| c.is_control() && !matches!(c, '\t' | '\n' | '\r'))
    {
        return None;
    }
    let inner = detect_counts(normalize_for_detection(text).as_bytes());
    inner.iter().any(|c| *c > 0).then_some(inner)
}

/// base64/base64url 디코더(패딩 없는 입력 허용). JWT 조각 검사와 공유한다.
fn decode_base64(core: &[u8]) -> Option<Vec<u8>> {
    let value = |b: u8| -> Option<u32> {
        match b {
            b'A'..=b'Z' => Some((b - b'A') as u32),
            b'a'..=b'z' => Some((b - b'a' + 26) as u32),
            b'0'..=b'9' => Some((b - b'0' + 52) as u32),
            b'+' | b'-' => Some(62),
            b'/' | b'_' => Some(63),
            _ => None,
        }
    };
    let mut out = Vec::with_capacity(core.len() * 3 / 4 + 3);
    for chunk in core.chunks(4) {
        if chunk.len() == 1 {
            return None;
        }
        let mut acc: u32 = 0;
        for b in chunk {
            acc = (acc << 6) | value(*b)?;
        }
        acc <<= 6 * (4 - chunk.len());
        out.push((acc >> 16) as u8);
        if chunk.len() > 2 {
            out.push((acc >> 8) as u8);
        }
        if chunk.len() > 3 {
            out.push(acc as u8);
        }
    }
    Some(out)
}

/// 하나라도 감지되면 즉시 종료한다(전부 검사하지 않는다).
/// base64 감싼 비밀까지 보려면 detect와 같은 경로를 써야 해 위임한다.
pub fn has_sensitive(text: &str) -> bool {
    !detect(text).is_empty()
}

/// 경고 문구용 라벨 목록. 예: ["API 키", "전화번호"]
pub fn labels(text: &str) -> Vec<&'static str> {
    detect(text).into_iter().map(|f| f.label).collect()
}

// ---------- 공통 도우미 ----------

fn is_digit(b: u8) -> bool {
    b.is_ascii_digit()
}

/// 앞 글자가 영숫자면 더 긴 토큰의 일부로 보고 후보에서 제외한다.
fn boundary_before(bytes: &[u8], start: usize) -> bool {
    start == 0 || !bytes[start - 1].is_ascii_alphanumeric()
}

fn digit_run_len(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && is_digit(bytes[end]) {
        end += 1;
    }
    end - start
}

/// (그룹별 (시작, 끝), 마지막 그룹 끝 위치, 구분자)
type DigitGroups = (Vec<(usize, usize)>, usize, Option<u8>);

/// 숫자 그룹들을 읽는다. 구분자는 '-'·' '·'.' 중 하나로 통일돼야 한다.
/// `first_run_len`을 주면 첫 그룹 길이를 다시 스캔하지 않는다.
/// 반환: (그룹별 (시작, 끝), 마지막 그룹 끝 위치, 구분자)
fn parse_digit_groups(
    bytes: &[u8],
    start: usize,
    max_groups: usize,
    first_run_len: Option<usize>,
) -> Option<DigitGroups> {
    if start >= bytes.len() || !is_digit(bytes[start]) {
        return None;
    }
    let mut groups = Vec::new();
    let mut pos = start;
    let mut separator: Option<u8> = None;
    loop {
        let len = match first_run_len {
            Some(len) if groups.is_empty() => len,
            _ => digit_run_len(bytes, pos),
        };
        if len == 0 {
            return None;
        }
        groups.push((pos, pos + len));
        pos += len;
        if groups.len() >= max_groups {
            break;
        }
        // 다음 그룹이 같은 구분자로 이어지는지 본다.
        if pos + 1 < bytes.len()
            && (bytes[pos] == b'-' || bytes[pos] == b' ' || bytes[pos] == b'.')
            && is_digit(bytes[pos + 1])
        {
            match separator {
                None => separator = Some(bytes[pos]),
                Some(sep) if sep == bytes[pos] => {}
                Some(_) => break,
            }
            pos += 1;
        } else {
            break;
        }
    }
    Some((groups, pos, separator))
}

/// 후보 뒤에 '-숫자'·'.숫자'가 이어지면 더 긴 숫자열의 일부로 보고 제외한다.
/// (공백 뒤 숫자는 문장 경계일 수 있어 제외 사유로 삼지 않는다.)
fn hyphen_digit_after(bytes: &[u8], end: usize) -> bool {
    end + 1 < bytes.len() && (bytes[end] == b'-' || bytes[end] == b'.') && is_digit(bytes[end + 1])
}

fn group_str(bytes: &[u8], group: (usize, usize)) -> &[u8] {
    &bytes[group.0..group.1]
}

// ---------- API 키 ----------

/// (접두사, 접두사 뒤 최소 토큰 길이)
const API_KEY_PREFIXES: &[(&str, usize)] = &[
    ("sk-ant-", 20),
    ("sk-proj-", 20),
    ("sk-", 20),
    ("gsk_", 20),
    ("xai-", 20),
    ("nvapi-", 20),
    ("pplx-", 20),
    ("csk-", 20),
    ("hf_", 20),
    ("r8_", 20),
    ("ghp_", 20),
    ("gho_", 20),
    ("ghu_", 20),
    ("ghs_", 20),
    ("ghr_", 20),
    ("github_pat_", 20),
    ("glpat-", 16),
    ("xoxb-", 16),
    ("xoxp-", 16),
    ("xoxa-", 16),
    ("AIza", 30),
    // AJ2+BH2: 접두사 범위 구멍 보완(전부 접미사 길이+숫자·영문 혼합 요구).
    ("xoxr-", 16),
    ("xoxs-", 16),
    ("xoxe-", 16),
    ("sk_live_", 16),
    ("sk_test_", 16),
    ("rk_live_", 16),
    ("rk_test_", 16),
    ("whsec_", 16),
    ("SG.", 20),
    ("ya29.", 20),
    ("dop_v1_", 20),
    ("npm_", 20),
    ("pypi-", 20),
    ("shpat_", 16),
    ("sbp_", 20),
    ("lin_api_", 20),
    ("ntn_", 20),
    ("secret_", 20),
    ("fw_", 20),
    ("gldt-", 16),
    ("glsoat-", 16),
    ("sq0atp-", 16),
    ("sq0csp-", 16),
];

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

/// 접두사 앞에 영숫자·'_'·'-'가 붙어 있으면 다른 단어의 일부다.
/// (예: "task-management-..." 안의 "sk-"는 키가 아니다.)
fn token_boundary_before(bytes: &[u8], start: usize) -> bool {
    start == 0 || {
        let prev = bytes[start - 1];
        !prev.is_ascii_alphanumeric() && prev != b'_' && prev != b'-'
    }
}

/// `from` 이후 `needle`의 다음 등장 위치. 첫 바이트 후보만 대조하므로
/// 접두사 길이(상수)만큼만 겹쳐 전체 선형 시간에 찾는다.
fn find_subslice(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || needle.len() > bytes.len() || from > bytes.len() - needle.len() {
        return None;
    }
    let last_start = bytes.len() - needle.len();
    let mut pos = from;
    while pos <= last_start {
        let rel = bytes[pos..=last_start]
            .iter()
            .position(|b| *b == needle[0])?;
        let candidate = pos + rel;
        if bytes[candidate..].starts_with(needle) {
            return Some(candidate);
        }
        pos = candidate + 1;
    }
    None
}

/// 대소문자 무시 부분 문자열 탐색(EP2 결함6): 접두사를 대문자로
/// 바꿔 쓴 키(SK-…, GHP_…)도 같은 키로 본다.
fn find_subslice_ci(bytes: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || needle.len() > bytes.len() || from > bytes.len() - needle.len() {
        return None;
    }
    let last_start = bytes.len() - needle.len();
    let mut pos = from;
    while pos <= last_start {
        let rel = bytes[pos..=last_start]
            .iter()
            .position(|b| b.eq_ignore_ascii_case(&needle[0]))?;
        let candidate = pos + rel;
        if bytes[candidate..candidate + needle.len()].eq_ignore_ascii_case(needle) {
            return Some(candidate);
        }
        pos = candidate + 1;
    }
    None
}

/// 접미사가 자리표시자·예시 패턴인지 본다(EP2 결함6 오탐 가드).
/// 대소문자 무시 탐지로 넓어진 만큼 example·xxxx·반복 패턴을 거른다.
fn is_placeholder_suffix(suffix: &[u8]) -> bool {
    let lower: Vec<u8> = suffix.iter().map(|b| b.to_ascii_lowercase()).collect();
    let text = String::from_utf8_lossy(&lower);
    // EV2 결함6: 자리표시자 표식이 접미사 중간에 우연히 낀 실키
    // (…example…·…xxxx…·…000000…)까지 억제하지 않게, 표식으로
    // 시작하는 접미사만 자리표시자로 본다.
    if [
        "example",
        "placeholder",
        "your-",
        "your_",
        "yourkey",
        "insert-",
        "insert_",
        "replace-",
        "replace_",
        "changeme",
        "dummy",
        "xxxx",
        "000000",
        "111111",
    ]
    .iter()
    .any(|marker| text.starts_with(marker))
    {
        return true;
    }
    // 서로 다른 문자가 3종 이하인 반복 패턴(a1a1a1…)은 예시로 본다.
    let mut distinct = [false; 256];
    for b in suffix {
        distinct[*b as usize] = true;
    }
    distinct.iter().filter(|seen| **seen).count() <= 3
}

/// API 키 탐지 건수. 접두사·AKIA·Bearer 패턴이 같은 토큰을 겹쳐 잡으면
/// 구간이 겹치는 탐지는 한 건으로 합친다(예: "Bearer sk-..."는 1건).
fn count_api_key(bytes: &[u8]) -> usize {
    // 모든 위치를 훑지 않고 접두사 등장 위치만 find로 찾는다.
    // 경계를 통과한 같은 접두사 후보끼리는 접미사 토큰 구간이 겹치지
    // 않으므로(겹치는 위치는 앞 글자가 토큰 문자라 경계에서 탈락)
    // 접미사 재스캔이 이차로 불어나지 않는다.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (prefix, min_suffix) in API_KEY_PREFIXES {
        let mut search_from = 0;
        while let Some(start) = find_subslice_ci(bytes, prefix.as_bytes(), search_from) {
            search_from = start + 1;
            if !token_boundary_before(bytes, start) {
                continue;
            }
            let suffix_start = start + prefix.len();
            let mut end = suffix_start;
            // 접미사 내부의 점(GLM·SendGrid 등 "id.secret" 형태)은 잇고,
            // 문장 끝 마침표(뒤가 토큰 문자가 아님)는 끊는다.
            while end < bytes.len()
                && (is_token_char(bytes[end])
                    || (bytes[end] == b'.'
                        && end + 1 < bytes.len()
                        && is_token_char(bytes[end + 1])))
            {
                end += 1;
            }
            let suffix = &bytes[suffix_start..end];
            // 길이 + 숫자·영문 혼합을 요구해 자리표시자·예시
            // 문자열의 오탐을 줄인다.
            // EV2 결함6: 숫자 없는 접두키도 대·소문자가 섞인 긴
            // 접미사면 키로 본다(소문자 단어 나열은 자리표시자 취급).
            let mixed_case = suffix.iter().any(|b| b.is_ascii_uppercase())
                && suffix.iter().any(|b| b.is_ascii_lowercase());
            if suffix.len() >= *min_suffix
                && (suffix.iter().any(|b| b.is_ascii_digit()) || mixed_case)
                && suffix.iter().any(|b| b.is_ascii_alphabetic())
                && !is_placeholder_suffix(suffix)
            {
                spans.push((start, end));
            }
        }
    }
    // AWS 액세스 키 ID: AKIA(영구)·ASIA(임시) + 대문자/숫자 16자.
    for aws_prefix in [b"AKIA".as_slice(), b"ASIA".as_slice()] {
        let mut search_from = 0;
        while let Some(start) = find_subslice_ci(bytes, aws_prefix, search_from) {
            search_from = start + 1;
            if !token_boundary_before(bytes, start) {
                continue;
            }
            let suffix = &bytes[start + 4..];
            if suffix.len() >= 16
                && suffix[..16].iter().all(|b| b.is_ascii_alphanumeric())
                && suffix[..16].iter().any(|b| b.is_ascii_digit())
                && (suffix.len() == 16 || !suffix[16].is_ascii_alphanumeric())
            {
                spans.push((start, start + 20));
            }
        }
    }
    // Twilio 계정 SID 형태: SK + 16진수 32자.
    let mut search_from = 0;
    while let Some(start) = find_subslice_ci(bytes, b"SK", search_from) {
        search_from = start + 1;
        if !token_boundary_before(bytes, start) {
            continue;
        }
        let suffix = &bytes[start + 2..];
        if suffix.len() >= 32
            && suffix[..32].iter().all(|b| b.is_ascii_hexdigit())
            && suffix[..32].iter().any(|b| b.is_ascii_digit())
            && (suffix.len() == 32 || !suffix[32].is_ascii_alphanumeric())
        {
            spans.push((start, start + 34));
        }
    }
    // 텔레그램 봇 토큰 형태: 숫자 8~10자리 ':' 토큰 35자 안팎.
    {
        let mut start = 0;
        while start < bytes.len() {
            if !is_digit(bytes[start]) || !boundary_before(bytes, start) {
                start += 1;
                continue;
            }
            let run = digit_run_len(bytes, start);
            let colon = start + run;
            if (8..=10).contains(&run) && colon < bytes.len() && bytes[colon] == b':' {
                let token_start = colon + 1;
                let mut end = token_start;
                while end < bytes.len() && is_token_char(bytes[end]) {
                    end += 1;
                }
                let token = &bytes[token_start..end];
                if (35..=40).contains(&token.len())
                    && token.iter().any(|b| b.is_ascii_digit())
                    && token.iter().any(|b| b.is_ascii_alphabetic())
                {
                    spans.push((start, end));
                    start = end;
                    continue;
                }
            }
            start += run.max(1);
        }
    }
    // Authorization: Bearer/Basic <긴 토큰> (대소문자 무시)
    for (scheme, min_token_len) in [(b"bearer".as_slice(), 20usize), (b"basic".as_slice(), 16)] {
        let mut search_from = 0;
        while search_from + scheme.len() <= bytes.len() {
            let Some(rel) = bytes[search_from..=bytes.len() - scheme.len()]
                .iter()
                .position(|b| *b == b'b' || *b == b'B')
            else {
                break;
            };
            let start = search_from + rel;
            search_from = start + 1;
            if !token_boundary_before(bytes, start)
                || !bytes[start..start + scheme.len()].eq_ignore_ascii_case(scheme)
            {
                continue;
            }
            let mut pos = start + scheme.len();
            // "Bearer 토큰"·"Bearer: 토큰"·"Bearer=토큰" 표기를 모두 본다.
            let mut saw_separator = false;
            while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
                pos += 1;
                saw_separator = true;
            }
            if pos < bytes.len() && (bytes[pos] == b':' || bytes[pos] == b'=') {
                pos += 1;
                saw_separator = true;
                while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
                    pos += 1;
                }
            }
            if !saw_separator {
                continue;
            }
            let token_start = pos;
            while pos < bytes.len()
                && (is_token_char(bytes[pos])
                    || matches!(bytes[pos], b'.' | b'~' | b'+' | b'/' | b'='))
            {
                pos += 1;
            }
            let token = &bytes[token_start..pos];
            // base64 자격증명은 숫자가 없을 수 있어 대·소문자 혼합도
            // 인정하되, 첫 글자만 대문자인 긴 영문 단어 설명
            // ("bearer Internationalization …")은 오탐이라 대문자가
            // 2자 이상 섞인 경우만 인정한다(EV2 결함6).
            let upper_count = token.iter().filter(|b| b.is_ascii_uppercase()).count();
            let mixed_case = upper_count >= 2 && token.iter().any(|b| b.is_ascii_lowercase());
            if token.len() >= min_token_len
                && token.iter().any(|b| b.is_ascii_alphabetic())
                && (token.iter().any(|b| b.is_ascii_digit()) || mixed_case)
            {
                spans.push((token_start, pos));
            }
        }
    }
    // 겹치는 구간은 같은 비밀로 보고 한 건으로 합친다.
    spans.sort_unstable();
    let mut count = 0;
    let mut merged_end = 0;
    for (start, end) in spans {
        if count == 0 || start >= merged_end {
            count += 1;
            merged_end = end;
        } else if end > merged_end {
            merged_end = end;
        }
    }
    count
}

// ---------- 개인키·비밀번호 대입·JWT ----------

fn count_private_key(bytes: &[u8]) -> usize {
    // -----BEGIN ... PRIVATE KEY----- (RSA/EC/OPENSSH/PGP 등 접두 포함)
    // BEGIN 뒤에 PRIVATE KEY-----가 이어지는 쌍만 한 건으로 센다.
    let text = String::from_utf8_lossy(bytes).to_ascii_uppercase();
    let mut count = 0;
    let mut search_from = 0;
    while let Some(rel) = text[search_from..].find("-----BEGIN") {
        let begin = search_from + rel;
        let Some(key_rel) = text[begin..].find("PRIVATE KEY") else {
            break;
        };
        // "PRIVATE KEY-----"와 PGP의 "PRIVATE KEY BLOCK-----"를 모두 본다.
        let after = begin + key_rel + "PRIVATE KEY".len();
        let rest = &text[after..];
        let rest = rest.strip_prefix(" BLOCK").unwrap_or(rest);
        if rest.starts_with("-----") {
            count += 1;
            search_from = after;
        } else {
            search_from = begin + "-----BEGIN".len();
        }
    }
    // 순서가 뒤바뀐 표기라도 기존 탐지(둘 다 있으면 감지)는 유지한다.
    if count == 0 && text.contains("-----BEGIN") && text.contains("PRIVATE KEY") {
        count = 1;
    }
    // PuTTY 개인키 파일 머리글.
    count += text.matches("PUTTY-USER-KEY-FILE-").count();
    // AGE 비밀키(EP2 결함9): AGE-SECRET-KEY-1 + bech32 58자.
    // 라벨 없는 WireGuard 키(44자 base64)는 일반 토큰과 구분이 안 돼
    // 아래 라벨형만 보고, 그 한계는 화면 고지에 적는다.
    {
        let bytes = text.as_bytes();
        let mut from = 0;
        while let Some(start) = find_subslice(bytes, b"AGE-SECRET-KEY-1", from) {
            from = start + 1;
            let tail = &bytes[start + 16..];
            if tail.len() >= 58
                && tail[..58].iter().all(|b| {
                    matches!(
                        b,
                        b'Q' | b'P'
                            | b'Z'
                            | b'R'
                            | b'Y'
                            | b'9'
                            | b'X'
                            | b'8'
                            | b'G'
                            | b'F'
                            | b'2'
                            | b'T'
                            | b'V'
                            | b'D'
                            | b'W'
                            | b'0'
                            | b'S'
                            | b'3'
                            | b'J'
                            | b'N'
                            | b'5'
                            | b'4'
                            | b'K'
                            | b'H'
                            | b'C'
                            | b'E'
                            | b'6'
                            | b'M'
                            | b'U'
                            | b'A'
                            | b'7'
                            | b'L'
                    )
                })
                && (tail.len() == 58 || !tail[58].is_ascii_alphanumeric())
            {
                count += 1;
            }
        }
    }
    // WireGuard 라벨형: PrivateKey/PresharedKey = 43자 base64 + '='.
    for label in ["PRIVATEKEY", "PRESHAREDKEY"] {
        let mut from = 0;
        while let Some(start) = find_subslice(text.as_bytes(), label.as_bytes(), from) {
            from = start + label.len();
            let rest = text[start + label.len()..].trim_start();
            let Some(rest) = rest.strip_prefix('=') else {
                continue;
            };
            let value = rest.trim_start();
            let token: String = value
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/' | '='))
                .collect();
            if token.len() == 44
                && token.ends_with('=')
                && token[..43]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '/'))
            {
                count += 1;
            }
        }
    }
    count
}

/// 자리표시자·환경변수 참조처럼 실제 비밀값이 아닌 대입값인지 본다.
/// (예: api_key=your_api_key_here, password=${DB_PASSWORD}, password=****)
fn is_placeholder_value(value: &str) -> bool {
    if value.starts_with(['<', '{', '$', '%']) {
        return true;
    }
    if [
        "null",
        "none",
        "undefined",
        "true",
        "false",
        "required",
        "optional",
    ]
    .contains(&value)
    {
        return true;
    }
    // 전부 같은 문자(aaaa·1111·****)는 가림·자리표시자로 본다.
    let mut chars = value.chars();
    if let Some(first) = chars.next() {
        if chars.all(|c| c == first) {
            return true;
        }
    }
    // EV2 결함6: 영문 자리표시자 표식은 값 시작에 있을 때만
    // 자리표시자로 본다(중간에 낀 실값 억제 방지). 한국어 안내
    // 표기와 부분 마스킹(****)은 중간에 있어도 자리표시자다.
    [
        "example",
        "placeholder",
        "changeme",
        "change-me",
        "change_me",
        "your-",
        "your_",
        "your ",
        "insert-",
        "insert_",
        "replace-",
        "replace_",
        "dummy",
        "xxxx",
    ]
    .iter()
    .any(|marker| value.starts_with(marker))
        || ["****", "여기에", "입력하", "입력해", "발급받"]
            .iter()
            .any(|marker| value.contains(marker))
}

/// 키 뒤 식별자 접미사 중 실제 비밀값을 담는 것만 허용한다.
/// password_hash·api_key_value는 보되 password_hint·api_key_id·
/// access_token_type 같은 설명·식별자 칸은 보지 않는다(오탐 가드).
const SECRET_SUFFIXES: &[&str] = &[
    "hash", "hashed", "value", "values", "text", "field", "key", "secret", "token", "code",
];

fn count_password_assignment(bytes: &[u8]) -> usize {
    // password=값 / passwd: 값 / 비밀번호=값 형태. 값이 4자 이상일 때만.
    // api_key·apikey·client_secret·access_token 대입도 같은 비밀 대입으로
    // 보되, 설명문 오탐을 줄이려고 값이 8자 이상일 때만 감지한다.
    // JSON 형태("api_key": "값")처럼 키 뒤 닫는 따옴표도 허용한다.
    // 접두 식별자(DB_PASSWORD·myPassword·user_api_key)와 허용 접미사
    // (password_hash)도 보되, notpassword처럼 경계 없는 합성어는 제외한다.
    // 서술형은 아래에서 숫자·기호 있는 값만 따로 본다(EP2 결함2).
    let text = String::from_utf8_lossy(bytes);
    let lower = text.to_lowercase();
    // 키 종류가 겹쳐 잡는 같은 대입은 구간 병합으로 한 건만 센다.
    let mut spans: Vec<(usize, usize)> = Vec::new();
    for (key, min_value_len) in [
        ("password", 4),
        ("pass word", 4),
        ("비밀 번호", 4),
        ("passwd", 4),
        ("비밀번호", 4),
        ("암호", 4),
        ("api_key", 8),
        ("api-key", 8),
        ("api key", 8),
        ("apikey", 8),
        ("client_secret", 8),
        ("client-secret", 8),
        ("client secret", 8),
        ("access_token", 8),
        ("access-token", 8),
        ("access token", 8),
        ("refresh_token", 8),
        ("auth_token", 8),
        ("bearer_token", 8),
        ("session_token", 8),
        ("secret_key", 8),
        ("secret-key", 8),
        ("secret key", 8),
        ("private_key", 8),
        ("private-key", 8),
        ("secret", 8),
        ("token", 12),
        ("pwd", 8),
    ] {
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(key) {
            let key_start = search_from + rel;
            // 더 긴 식별자의 일부면 건너뛴다. 단 '_'·'-' 뒤 접두 식별자
            // (DB_PASSWORD)와 camelCase 경계(myPassword)는 허용한다.
            if key_start > 0 {
                let prev = lower[..key_start].chars().next_back().unwrap_or(' ');
                if prev.is_ascii_alphanumeric() {
                    let camel_boundary = text
                        .get(key_start..)
                        .and_then(|rest| rest.chars().next())
                        .is_some_and(|c| c.is_ascii_uppercase())
                        && (prev.is_ascii_lowercase() || prev.is_ascii_digit());
                    if !camel_boundary {
                        search_from = key_start + key.len();
                        continue;
                    }
                }
            }
            let after_key = key_start + key.len();
            let mut pos = after_key;
            // 허용 접미사(_hash·Value·1 등)를 건너뛴다. 허용 목록에 없는
            // 접미사가 붙으면 다른 칸(hint·id 등)이므로 이 후보를 버린다.
            let mut suffix_ok = true;
            loop {
                let rest = &lower[pos..];
                if (rest.starts_with('_') || rest.starts_with('-'))
                    && rest[1..].starts_with(|c: char| c.is_ascii_alphanumeric())
                {
                    let seg_len = rest[1..]
                        .find(|c: char| !c.is_ascii_alphanumeric())
                        .unwrap_or(rest.len() - 1);
                    let segment = &rest[1..1 + seg_len];
                    if SECRET_SUFFIXES.contains(&segment)
                        || (segment.len() == 1 && segment.bytes().all(|b| b.is_ascii_digit()))
                    {
                        pos += 1 + seg_len;
                        continue;
                    }
                    suffix_ok = false;
                    break;
                }
                // camelCase 접미사(passwordHash·apiKeyValue).
                let orig_upper = text
                    .get(pos..)
                    .and_then(|rest| rest.chars().next())
                    .is_some_and(|c| c.is_ascii_uppercase());
                if orig_upper && rest.starts_with(|c: char| c.is_ascii_alphabetic()) {
                    let seg_len = rest
                        .find(|c: char| !c.is_ascii_alphanumeric())
                        .unwrap_or(rest.len());
                    if SECRET_SUFFIXES.contains(&&rest[..seg_len]) {
                        pos += seg_len;
                        continue;
                    }
                    suffix_ok = false;
                }
                break;
            }
            if !suffix_ok {
                search_from = after_key;
                continue;
            }
            // 공백 → (JSON 키 닫는 따옴표) → 공백 → '='·':'·'=>'
            pos += lower[pos..].len() - lower[pos..].trim_start_matches([' ', '\t']).len();
            if lower[pos..].starts_with('"') || lower[pos..].starts_with('\'') {
                pos += 1;
                pos += lower[pos..].len() - lower[pos..].trim_start_matches([' ', '\t']).len();
            }
            let separator_len = if lower[pos..].starts_with("=>") {
                2
            } else if lower[pos..].starts_with('=') || lower[pos..].starts_with(':') {
                1
            } else {
                0
            };
            if separator_len > 0 {
                pos += separator_len;
                pos += lower[pos..].len()
                    - lower[pos..]
                        .trim_start_matches([' ', '\t', '"', '\'', '`'])
                        .len();
                // YAML형 개행값(EV2 결함6): "password:\n  값"처럼
                // 구분자 뒤 줄바꿈+들여쓰기로 값이 이어지면 그 값을
                // 본다. 들여쓰기 없는 다음 줄은 새 항목·문장이라
                // 보지 않는다.
                if lower[pos..].starts_with('\n') || lower[pos..].starts_with("\r\n") {
                    let after_nl = pos
                        + if lower[pos..].starts_with("\r\n") {
                            2
                        } else {
                            1
                        };
                    let indent = lower[after_nl..].len()
                        - lower[after_nl..].trim_start_matches([' ', '\t']).len();
                    if indent > 0 {
                        pos = after_nl + indent;
                        // YAML 목록 항목("- 값")도 값으로 본다.
                        if lower[pos..].starts_with("- ") {
                            pos += 2;
                            pos += lower[pos..].len()
                                - lower[pos..].trim_start_matches([' ', '\t']).len();
                        }
                        pos += lower[pos..].len()
                            - lower[pos..].trim_start_matches(['"', '\'', '`']).len();
                    }
                }
                let value = &lower[pos..];
                let value_bytes: usize = value
                    .chars()
                    .take_while(|c| {
                        !c.is_whitespace()
                            && *c != '"'
                            && *c != '\''
                            && *c != '`'
                            && *c != ';'
                            && *c != ','
                            && *c != '}'
                            && *c != ']'
                            && *c != ')'
                    })
                    .map(|c| c.len_utf8())
                    .sum();
                let value_text = &value[..value_bytes];
                let value_len = value_text.chars().count();
                // pwd는 현재 폴더 경로(pwd=/home/...)와 겹쳐 경로형 값은 뺀다.
                let path_like = key == "pwd" && value_text.starts_with(['/', '.', '~']);
                if value_len >= min_value_len && !path_like && !is_placeholder_value(value_text) {
                    spans.push((key_start, pos + value_bytes));
                    search_from = pos + value_bytes;
                    continue;
                }
            }
            search_from = after_key;
        }
    }
    // 서술형(EP2 결함2·EV2 결함6): "비밀번호는 hunter2secret이다"·
    // "password is/was …"도 본다. 숫자·기호 있는 값과 8자 이상
    // 순수 영문 값을 보되, 길이 설명("8자 이상")·상태 설명
    // ("important123"·"중요123합니다")·자리표시자는 거른다.
    // 순수 한국어 단어 값은 오탐이 커 고지로 남긴다.
    for marker in [
        "비밀번호는",
        "비밀번호가",
        "비밀번호은",
        "암호는",
        "암호가",
        "password is",
        "password was",
        "passwd is",
        "passwd was",
    ] {
        let mut from = 0;
        while let Some(rel) = lower[from..].find(marker) {
            let start = from + rel;
            from = start + marker.len();
            let rest = lower[start + marker.len()..]
                .trim_start_matches([' ', '\t', '"', '\'', '`', ':', '=']);
            let value: String = rest
                .chars()
                .take_while(|c| {
                    !c.is_whitespace() && !matches!(c, '"' | '\'' | '`' | ',' | ';' | ')' | ']')
                })
                .collect();
            let mut value = value.trim_end_matches(['.', '!', '?']);
            // 한국어 서술 어미를 반복해 떼어낸다("중요123합니다" 등).
            loop {
                let trimmed = value
                    .trim_end_matches("입니다")
                    .trim_end_matches("이에요")
                    .trim_end_matches("예요")
                    .trim_end_matches("이다")
                    .trim_end_matches("이야")
                    .trim_end_matches("합니다")
                    .trim_end_matches("해요")
                    .trim_end_matches("하다")
                    .trim_end_matches("임");
                if trimmed == value {
                    break;
                }
                value = trimmed;
            }
            let len_ok = value.chars().count() >= 4;
            let has_digit_or_symbol = value.chars().any(|c| c.is_ascii_digit())
                || value.chars().any(|c| {
                    matches!(c, '!' | '@' | '#' | '$' | '%' | '^' | '&' | '*' | '-' | '_')
                });
            // 순수 영문 값(EV2 결함6): 8자 이상 영문(-·_ 포함)도 값으로 본다.
            let pure_english = value.chars().count() >= 8
                && value
                    .chars()
                    .all(|c| c.is_ascii_alphabetic() || matches!(c, '-' | '_'));
            // "8자 이상"·"12자리" 같은 길이 설명은 값이 아니다.
            let length_desc = value
                .trim_start_matches(|c: char| c.is_ascii_digit())
                .starts_with(['자', '개'])
                || value.starts_with("자리");
            // 상태 설명 오탐 가드(EV2 결함6): 끝 숫자·기호를 떼어낸
            // 핵심어가 설명 단어면 값이 아니다("important123").
            let core = value.trim_end_matches(|c: char| {
                c.is_ascii_digit()
                    || matches!(c, '!' | '@' | '#' | '$' | '%' | '^' | '&' | '*' | '-' | '_')
            });
            let descriptor = [
                "important",
                "necessary",
                "required",
                "essential",
                "confidential",
                "unknown",
                "forgotten",
                "changed",
                "expired",
                "incorrect",
                "invalid",
                "correct",
                "accepted",
                "rejected",
                "protected",
                "encrypted",
                "hashed",
                "stored",
                "managed",
                "updated",
                "created",
                "personal",
                "private",
                "strong",
                "weak",
                "secure",
                "hidden",
                "중요",
                "필요",
                "비밀",
                "안전",
                "강력",
                "약함",
                "길게",
                "짧게",
            ]
            .contains(&core);
            if len_ok
                && (has_digit_or_symbol || pure_english)
                && !length_desc
                && !descriptor
                && !is_placeholder_value(value)
            {
                spans.push((start, start + marker.len() + value.len()));
            }
        }
    }
    spans.sort_unstable();
    let mut count = 0;
    let mut merged_end = 0;
    for (start, end) in spans {
        if count == 0 || start >= merged_end {
            count += 1;
            merged_end = end;
        } else if end > merged_end {
            merged_end = end;
        }
    }
    count
}

fn count_jwt(bytes: &[u8]) -> usize {
    // EP2 결함5: eyJ 접두가 아니라 3조각 base64url 구조로 판정한다.
    // header·payload 조각을 풀어 JSON 객체이고 header에 alg가 있을
    // 때만 JWT로 본다(alg가 eyJ로 시작하지 않는 헤더·공백 포함 JSON도
    // 잡고, 파일명·버전 표기 같은 점 2개 토큰은 거른다).
    // signature는 4자 이상 또는 빈 값(alg=none·잘린 토큰)을 본다.
    // EV2 결함4: 최대 구간이 정확히 3조각일 때만 보면 "x.<JWT>"·
    // "<JWT>.txt"처럼 앞뒤에 점 구간이 붙은 토큰을 놓친다. 최대
    // 구간 안의 연속 3조각 창을 모두 검사하되, header alg JSON
    // 검증이 있어 파일명·버전 표기는 여전히 걸리지 않는다.
    let is_b64url = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    let json_object = |segment: &[u8]| -> Option<String> {
        let decoded = decode_base64(segment)?;
        let text = String::from_utf8(decoded).ok()?;
        let trimmed = text.trim();
        (trimmed.starts_with('{') && trimmed.ends_with('}')).then(|| trimmed.to_string())
    };
    fn strip_pad(seg: &[u8]) -> &[u8] {
        let mut seg = seg;
        while seg.last() == Some(&b'=') {
            seg = &seg[..seg.len() - 1];
        }
        seg
    }
    let mut count = 0;
    let mut start = 0;
    while start < bytes.len() {
        if !is_b64url(bytes[start]) {
            start += 1;
            continue;
        }
        // base64url·점·패딩으로 이어진 최대 구간을 한 번에 본다.
        let mut end = start;
        while end < bytes.len()
            && (is_b64url(bytes[end]) || bytes[end] == b'.' || bytes[end] == b'=')
        {
            end += 1;
        }
        let run = &bytes[start..end];
        start = end;
        // 문장 끝 마침표는 떼되, 빈 서명(끝점 1개)은 남긴다.
        let run = match run.iter().rposition(|b| *b != b'.') {
            Some(last) if run.len() - last > 2 => &run[..=last],
            _ => run,
        };
        let segments: Vec<&[u8]> = run.split(|b| *b == b'.').collect();
        if segments.len() < 3 {
            continue;
        }
        let mut i = 0;
        while i + 2 < segments.len() {
            let (header, payload, signature) = (
                strip_pad(segments[i]),
                strip_pad(segments[i + 1]),
                strip_pad(segments[i + 2]),
            );
            let valid = header.len() >= 8
                && payload.len() >= 4
                && (signature.len() >= 4 || signature.is_empty())
                && json_object(header).is_some_and(|json| json.contains("\"alg\""))
                && json_object(payload).is_some();
            if valid {
                count += 1;
                i += 3;
            } else {
                i += 1;
            }
        }
    }
    count
}

// ---------- 주민등록번호 형식 ----------

fn count_resident_registration_number(bytes: &[u8]) -> usize {
    let mut count = 0;
    // 숫자 구간을 한 번씩만 순회한다. 구간 내부 위치는 앞 글자가
    // 숫자라 경계 검사를 통과할 수 없으므로 구간 끝으로 건너뛴다.
    let mut start = 0;
    while start < bytes.len() {
        if !is_digit(bytes[start]) {
            start += 1;
            continue;
        }
        let run = digit_run_len(bytes, start);
        if boundary_before(bytes, start) {
            // 구분자형: 생년월일 6자리-성별자리 포함 7자리('-'·' '·'.')
            if start + 14 <= bytes.len()
                && run == 6
                && matches!(bytes[start + 6], b'-' | b' ' | b'.')
                && digit_run_len(bytes, start + 7) == 7
                && !hyphen_digit_after(bytes, start + 14)
            {
                let mut digits = [0u8; 13];
                digits[..6].copy_from_slice(&bytes[start..start + 6]);
                digits[6..].copy_from_slice(&bytes[start + 7..start + 14]);
                if valid_rrn(&digits, false) {
                    count += 1;
                    start += 14;
                    continue;
                }
            }
            // 연속 13자리: 주문번호 등과 겹치기 쉬워 체크섬까지 맞아야 인정한다.
            if run == 13 {
                let mut digits = [0u8; 13];
                digits.copy_from_slice(&bytes[start..start + 13]);
                if valid_rrn(&digits, true) {
                    count += 1;
                }
            }
        }
        start += run;
    }
    count
}

/// 생년월일 유효성 + 성별자리(1~8) 검증.
/// `require_checksum`이면 검증번호(마지막 자리)까지 확인한다.
/// 2020년 이후 발급분은 뒷자리가 임의번호라 체크섬이 안 맞을 수 있어
/// 하이픈형에는 체크섬을 요구하지 않는다.
fn valid_rrn(digits: &[u8; 13], require_checksum: bool) -> bool {
    let num = |i: usize| (digits[i] - b'0') as u32;
    let yy = num(0) * 10 + num(1);
    let month = num(2) * 10 + num(3);
    let day = num(4) * 10 + num(5);
    let gender = num(6);
    let century = match gender {
        1 | 2 | 5 | 6 => 1900,
        3 | 4 | 7 | 8 => 2000,
        _ => return false,
    };
    if !(1..=12).contains(&month) || day == 0 {
        return false;
    }
    let year = century + yy;
    let leap = (year % 4 == 0 && year % 100 != 0) || year % 400 == 0;
    let days_in_month = match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if leap {
                29
            } else {
                28
            }
        }
        _ => unreachable!(),
    };
    if day > days_in_month {
        return false;
    }
    if require_checksum {
        const WEIGHTS: [u32; 12] = [2, 3, 4, 5, 6, 7, 8, 9, 2, 3, 4, 5];
        let sum: u32 = (0..12).map(|i| num(i) * WEIGHTS[i]).sum();
        let check = (11 - (sum % 11)) % 10;
        if check != num(12) {
            return false;
        }
    }
    true
}

// ---------- 전화번호 ----------

const MOBILE_PREFIXES: &[&[u8]] = &[b"010", b"011", b"016", b"017", b"018", b"019"];
const AREA_CODES: &[&[u8]] = &[
    b"031", b"032", b"033", b"041", b"042", b"043", b"044", b"051", b"052", b"053", b"054", b"055",
    b"061", b"062", b"063", b"064", b"070",
];
/// EP2 결함7: 수신자부담·평생·정보이용료 국번. 050은 뒤 1자리가 더 붙는
/// 4자리 국번(0505 등)이라 접두로만 본다.
const SPECIAL_PREFIXES: &[&[u8]] = &[b"080", b"060"];
const SPECIAL_4_PREFIXES: &[&[u8]] = &[b"050"];

/// 국내 국번(휴대폰·서울·지역·070·080·060·050x)인지 본다.
fn is_domestic_prefix(first: &[u8]) -> bool {
    MOBILE_PREFIXES.contains(&first)
        || first == b"02"
        || AREA_CODES.contains(&first)
        || SPECIAL_PREFIXES.contains(&first)
        || (first.len() == 4 && SPECIAL_4_PREFIXES.iter().any(|p| first.starts_with(p)))
}

/// 국제표기에서 0을 뺀 국번(10·11·31·2·70 등)인지 본다.
fn is_intl_prefix(first: &[u8]) -> bool {
    matches!(
        first,
        b"10"
            | b"11"
            | b"16"
            | b"17"
            | b"18"
            | b"19"
            | b"2"
            | b"31"
            | b"32"
            | b"33"
            | b"41"
            | b"42"
            | b"43"
            | b"44"
            | b"51"
            | b"52"
            | b"53"
            | b"54"
            | b"55"
            | b"61"
            | b"62"
            | b"63"
            | b"64"
            | b"70"
            | b"80"
            | b"60"
    ) || (first.len() == 3 && first.starts_with(b"50"))
}

/// 대표번호(15xx·16xx·18xx-xxxx)인지 본다.
fn is_representative(first: &[u8], second_len: usize) -> bool {
    first.len() == 4 && second_len == 4 && matches!(&first[..2], b"15" | b"16" | b"18")
}

fn count_phone(bytes: &[u8]) -> usize {
    let mut count = 0;
    // 숫자 구간 내부 시작점은 건너뛴다(주민번호 검사와 같은 이유).
    // 구분자 뒤 다음 구간 시작점은 그대로 후보가 된다.
    let mut start = 0;
    while start < bytes.len() {
        // 국제표기 +82 10-XXXX-XXXX (+82 뒤 0 생략형만)
        if bytes[start] == b'+' && bytes[start..].starts_with(b"+82") {
            let mut pos = start + 3;
            if pos < bytes.len() && (bytes[pos] == b'-' || bytes[pos] == b' ') {
                pos += 1;
            }
            if let Some((groups, end, _)) = parse_digit_groups(bytes, pos, 3, None) {
                // +82 10-…(0 생략)·+82 010-…(0 유지)·+82 31-…·+82 2-… 전부.
                if groups.len() == 3
                    && (is_intl_prefix(group_str(bytes, groups[0]))
                        || is_domestic_prefix(group_str(bytes, groups[0])))
                    && (3..=4).contains(&(groups[1].1 - groups[1].0))
                    && groups[2].1 - groups[2].0 == 4
                    && !hyphen_digit_after(bytes, end)
                {
                    count += 1;
                    start = end;
                    continue;
                }
                // +82 뒤 연속형: 8210…·82010…·8231…(국번+3/4+4자리).
                if groups.len() == 1 {
                    let digits = group_str(bytes, groups[0]);
                    let intl_len = [2usize, 3, 4].into_iter().any(|plen| {
                        digits.len() > plen
                            && (is_intl_prefix(&digits[..plen])
                                || is_domestic_prefix(&digits[..plen]))
                            && matches!(digits.len() - plen, 7 | 8)
                    });
                    if intl_len && !hyphen_digit_after(bytes, end) {
                        count += 1;
                        start = end;
                        continue;
                    }
                }
            }
            start += 1;
            continue;
        }
        // 괄호형: (010) 0000-0000 / (02) 000-0000
        if bytes[start] == b'(' {
            if let Some((groups, end, _)) = parse_digit_groups(bytes, start + 1, 1, None) {
                let first = group_str(bytes, groups[0]);
                let known_prefix = is_domestic_prefix(first);
                if known_prefix && end < bytes.len() && bytes[end] == b')' {
                    let mut pos = end + 1;
                    if pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'-') {
                        pos += 1;
                    }
                    if let Some((tail, tail_end, _)) = parse_digit_groups(bytes, pos, 2, None) {
                        if tail.len() == 2
                            && (3..=4).contains(&(tail[0].1 - tail[0].0))
                            && tail[1].1 - tail[1].0 == 4
                            && !hyphen_digit_after(bytes, tail_end)
                        {
                            count += 1;
                            start = tail_end;
                            continue;
                        }
                    }
                }
            }
            start += 1;
            continue;
        }
        if !is_digit(bytes[start]) {
            start += 1;
            continue;
        }
        let run = digit_run_len(bytes, start);
        if boundary_before(bytes, start) {
            // 국가번호형: 82-10-…·82-010-…·82-31-… (+ 없는 표기)
            if run == 2 && &bytes[start..start + 2] == b"82" {
                if let Some((groups, end, _)) = parse_digit_groups(bytes, start, 4, Some(run)) {
                    if groups.len() == 4
                        && (is_intl_prefix(group_str(bytes, groups[1]))
                            || is_domestic_prefix(group_str(bytes, groups[1])))
                        && (3..=4).contains(&(groups[2].1 - groups[2].0))
                        && groups[3].1 - groups[3].0 == 4
                        && !hyphen_digit_after(bytes, end)
                    {
                        count += 1;
                        start = end;
                        continue;
                    }
                }
            }
            // 연속형(EP2 결함7): 휴대폰 11자리, 서울 9~10자리,
            // 지역·070·080·060 10~11자리, 050x 11~12자리.
            // 국번이 확정된 길이만 봐 주문번호 오탐을 줄인다.
            let continuous = {
                let d = &bytes[start..start + run];
                (run == 11 && MOBILE_PREFIXES.contains(&&d[..3]))
                    || (matches!(run, 9 | 10) && &d[..2] == b"02")
                    || (matches!(run, 10 | 11)
                        && (AREA_CODES.contains(&&d[..3]) || SPECIAL_PREFIXES.contains(&&d[..3])))
                    || (matches!(run, 11 | 12) && &d[..3] == b"050")
            };
            if continuous {
                count += 1;
                start += run;
                continue;
            }
            // 구분자형: 휴대폰/서울/지역/070/080/060/050x + 대표번호 15xx-xxxx
            if let Some((groups, end, _)) = parse_digit_groups(bytes, start, 3, Some(run)) {
                if !hyphen_digit_after(bytes, end) {
                    let first = group_str(bytes, groups[0]);
                    if groups.len() == 2 && is_representative(first, groups[1].1 - groups[1].0) {
                        count += 1;
                        start = end;
                        continue;
                    }
                    if groups.len() == 3 {
                        let second_len = groups[1].1 - groups[1].0;
                        let third_len = groups[2].1 - groups[2].0;
                        if is_domestic_prefix(first)
                            && (3..=4).contains(&second_len)
                            && third_len == 4
                        {
                            count += 1;
                            start = end;
                            continue;
                        }
                    }
                }
            }
        }
        start += run;
    }
    count
}

// ---------- 카드번호 ----------

fn luhn_ok(digits: &[u8]) -> bool {
    let mut sum = 0u32;
    for (i, d) in digits.iter().rev().enumerate() {
        let mut v = (d - b'0') as u32;
        if i % 2 == 1 {
            v *= 2;
            if v > 9 {
                v -= 9;
            }
        }
        sum += v;
    }
    sum.is_multiple_of(10)
}

/// 카드 브랜드 대역(EP2 결함4): Mastercard 2시리즈(2221~2720)·
/// Mir(2200~2204)·Troy(9792)까지 포함한다. 대역 밖 첫 자리는
/// Luhn이 맞아도 카드로 보지 않는다.
fn card_brand_ok(digits: &[u8]) -> bool {
    let num = |n: usize| -> u32 {
        digits[..n]
            .iter()
            .fold(0u32, |acc, d| acc * 10 + (d - b'0') as u32)
    };
    let len = digits.len();
    match digits[0] {
        b'4' => matches!(len, 13 | 16 | 19), // Visa
        b'5' => {
            (51..=55).contains(&num(2)) && len == 16 // Mastercard
            || matches!(num(4), 5018 | 5020 | 5038 | 5893) && (13..=19).contains(&len)
        } // Maestro
        b'2' => {
            ((2221..=2720).contains(&num(4)) && len == 16) // Mastercard 2시리즈
            || ((2200..=2204).contains(&num(4)) && (16..=19).contains(&len))
        } // Mir
        b'3' => {
            (matches!(num(2), 34 | 37) && len == 15) // Amex
            || (((300..=305).contains(&num(3)) || matches!(num(2), 36 | 38 | 39))
                && matches!(len, 14 | 16)) // Diners
            || ((3528..=3589).contains(&num(4)) && (16..=19).contains(&len))
        } // JCB
        b'6' => {
            ((num(4) == 6011 || num(2) == 65 || (644..=649).contains(&num(3))
            || (622126..=622925).contains(&num(6)))
            && matches!(len, 16 | 19)) // Discover
            || (num(2) == 62 && (16..=19).contains(&len)) // UnionPay
            || (matches!(num(4), 6304 | 6759) || (6761..=6763).contains(&num(4)))
                && (13..=19).contains(&len)
        } // Maestro
        b'9' => num(4) == 9792 && len == 16, // Troy
        _ => false,
    }
}

fn valid_card_digits(digits: &[u8]) -> bool {
    (13..=19).contains(&digits.len())
        && card_brand_ok(digits)
        && !digits.iter().all(|d| *d == digits[0])
        && luhn_ok(digits)
}

fn count_card(bytes: &[u8]) -> usize {
    let mut count = 0;
    // 숫자 구간 내부 시작점은 건너뛴다(주민번호 검사와 같은 이유).
    // 구분자 뒤 다음 구간 시작점은 그대로 후보가 된다.
    let mut start = 0;
    while start < bytes.len() {
        if !is_digit(bytes[start]) {
            start += 1;
            continue;
        }
        let run = digit_run_len(bytes, start);
        if !boundary_before(bytes, start) {
            start += run;
            continue;
        }
        // 연속형 13~19자리(EP2 결함4: 13·17·18자리 포함). 브랜드
        // 대역+Luhn을 함께 봐 주민번호·주문번호와 가른다.
        if (13..=19).contains(&run) && valid_card_digits(&bytes[start..start + run]) {
            count += 1;
            start += run;
            continue;
        }
        // 구분자형: 4-4-4-4, 4-6-5(아멕스), 4-6-4, 4-4-4-4-3 등.
        // 탐지하면 후보 끝까지 건너뛰어 같은 번호의 뒷부분을 다시 세지 않는다.
        let mut matched_end: Option<usize> = None;
        if let Some((groups, _, _)) = parse_digit_groups(bytes, start, 5, Some(run)) {
            if groups.len() >= 3 {
                // 뒤에 숫자 그룹이 더 붙은 경우를 위해 긴 후보부터 본다.
                for take in (3..=groups.len()).rev() {
                    let candidate = &groups[..take];
                    let end = candidate[take - 1].1;
                    if hyphen_digit_after(bytes, end) {
                        continue;
                    }
                    let lens: Vec<usize> = candidate.iter().map(|g| g.1 - g.0).collect();
                    // 4-4-4-1(13자리)·4-4-4-4-1(17자리)처럼 마지막
                    // 그룹이 1~2자리인 형태도 본다(EP2 결함4).
                    let shape_ok = lens[0] == 4
                        && lens[1..take - 1].iter().all(|l| *l == 4 || *l == 6)
                        && (1..=5).contains(&lens[take - 1]);
                    if !shape_ok {
                        continue;
                    }
                    let digits: Vec<u8> = candidate
                        .iter()
                        .flat_map(|g| bytes[g.0..g.1].iter().copied())
                        .collect();
                    if valid_card_digits(&digits) {
                        count += 1;
                        matched_end = Some(end);
                        break;
                    }
                }
            }
        }
        start = matched_end.unwrap_or(start + run);
    }
    count
}

// ---------- 이메일 ----------

fn count_email(bytes: &[u8]) -> usize {
    let mut count = 0;
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] != b'@' {
            at += 1;
            continue;
        }
        // 로컬 파트: @ 앞 허용 문자 구간
        let mut local_start = at;
        while local_start > 0 {
            let b = bytes[local_start - 1];
            if b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'%' | b'+' | b'-') {
                local_start -= 1;
            } else {
                break;
            }
        }
        let local = &bytes[local_start..at];
        if local.is_empty()
            || local.len() > 64
            || local[0] == b'.'
            || local[local.len() - 1] == b'.'
            || local.windows(2).any(|w| w == b"..")
        {
            at += 1;
            continue;
        }
        // 도메인: @ 뒤 허용 문자 구간(문장 끝 마침표는 떼어낸다)
        let mut domain_end = at + 1;
        while domain_end < bytes.len() {
            let b = bytes[domain_end];
            if b.is_ascii_alphanumeric() || b == b'.' || b == b'-' {
                domain_end += 1;
            } else {
                break;
            }
        }
        let mut domain = &bytes[at + 1..domain_end];
        while domain.last() == Some(&b'.') {
            domain = &domain[..domain.len() - 1];
        }
        if domain.is_empty() || !domain.contains(&b'.') {
            at += 1;
            continue;
        }
        let labels: Vec<&[u8]> = domain.split(|b| *b == b'.').collect();
        let labels_ok = labels.iter().all(|label| {
            !label.is_empty()
                && label[0] != b'-'
                && label[label.len() - 1] != b'-'
                && label
                    .iter()
                    .all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        });
        let tld = labels[labels.len() - 1];
        if labels_ok && tld.len() >= 2 && tld.iter().all(|b| b.is_ascii_alphabetic()) {
            count += 1;
            // 탐지한 주소 끝부터 다시 찾아 같은 주소를 겹쳐 세지 않는다.
            at = domain_end;
            continue;
        }
        at += 1;
    }
    count
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str) -> Vec<SensitiveKind> {
        detect(text).into_iter().map(|f| f.kind).collect()
    }

    /// 주민번호 형식 테스트 문자열은 조각을 이어 붙여 만든다.
    /// (합성 패턴이며, 소스에 완성형 번호를 남기지 않기 위함)
    fn rrn(birth: &str, tail: &str) -> String {
        format!("{birth}-{tail}")
    }

    #[test]
    fn detects_api_key_prefixes() {
        // 전부 가짜 패턴(실제 키 아님).
        assert_eq!(
            kinds(concat!("키: sk", "-Ab3dEf6hIjKlMnOpQrStUvWx")),
            vec![SensitiveKind::ApiKey]
        );
        assert_eq!(
            kinds(concat!("gs", "k_Ab3dEf6hIjKlMnOpQrStUvWxYz0123456789")),
            vec![SensitiveKind::ApiKey]
        );
        assert_eq!(
            kinds(concat!("AIza", "SyAb3dEf6hIjKlMn", "OpQrStUvWxYz0123")),
            vec![SensitiveKind::ApiKey]
        );
        assert_eq!(
            kinds(concat!("Authorization: Bear", "er Ab3dEf6hIjKlMnOpQrStUv")),
            vec![SensitiveKind::ApiKey]
        );
        assert_eq!(
            kinds(concat!("AKIA", "IOSFODNN", "7EXAMPLE")),
            vec![SensitiveKind::ApiKey]
        );
    }

    #[test]
    fn api_key_false_positives() {
        assert!(kinds("sk-short").is_empty());
        assert!(
            kinds(concat!("sk", "-aaaaaaaaaaaaaaaaaaaaaaaa")).is_empty(),
            "숫자 없는 자리표시자"
        );
        assert!(kinds(concat!("task", "-management-1234567890abcdefgh")).is_empty());
        assert!(kinds("sk- 라고 쓰면 접두사 설명").is_empty());
        assert!(kinds("모델명은 gpt-oss-120b 입니다").is_empty());
    }

    #[test]
    fn detects_rrn_hyphen_and_contiguous() {
        // 가짜 패턴(체크섬까지 맞춘 합성 번호).
        let hyphen = rrn("900101", "1234568");
        assert_eq!(
            kinds(&format!("번호 {hyphen} 확인")),
            vec![SensitiveKind::ResidentRegistrationNumber]
        );
        let contiguous = format!("{}{}", "900101", "1234568");
        assert_eq!(
            kinds(&contiguous),
            vec![SensitiveKind::ResidentRegistrationNumber]
        );
        // 2000-02-29(윤년) + 성별자리 3: 유효.
        assert_eq!(
            kinds(&rrn("000229", "3456781")),
            vec![SensitiveKind::ResidentRegistrationNumber]
        );
    }

    #[test]
    fn rrn_false_positives() {
        assert!(kinds(&rrn("901301", "1234567")).is_empty(), "13월 없음");
        assert!(kinds(&rrn("900132", "1234567")).is_empty(), "1월 32일 없음");
        assert!(
            kinds(&rrn("990229", "1234567")).is_empty(),
            "1999년은 윤년 아님"
        );
        assert!(
            kinds(&rrn("900101", "0234567")).is_empty(),
            "성별자리 0 제외"
        );
        assert!(
            kinds(&rrn("900101", "9234567")).is_empty(),
            "성별자리 9 제외"
        );
        let bad_checksum = format!("{}{}", "900101", "1234567");
        assert!(kinds(&bad_checksum).is_empty(), "연속형 체크섬 불일치");
        assert!(kinds(&rrn("123456", "7890123")).is_empty(), "날짜 아님");
        assert!(kinds(&rrn("900101", "123456")).is_empty(), "뒷자리 6개");
    }

    #[test]
    fn detects_phone_numbers() {
        // 가짜 패턴(0000 대역).
        assert_eq!(kinds("연락처 010-0000-0000"), vec![SensitiveKind::Phone]);
        assert_eq!(kinds("01000000000"), vec![SensitiveKind::Phone]);
        assert_eq!(kinds("사무실 02-000-0000"), vec![SensitiveKind::Phone]);
        assert_eq!(kinds("031-000-0000"), vec![SensitiveKind::Phone]);
        assert_eq!(kinds("+82 10-0000-0000"), vec![SensitiveKind::Phone]);
    }

    #[test]
    fn phone_false_positives() {
        assert!(kinds("날짜 2026-12-17").is_empty());
        assert!(kinds("010-12-3456").is_empty(), "가운데 자리 부족");
        assert!(kinds("099-0000-0000").is_empty(), "없는 국번");
        assert!(kinds("1234-5678").is_empty());
        assert!(kinds("010-0000-0000-1").is_empty(), "더 긴 숫자열의 일부");
    }

    #[test]
    fn detects_card_numbers_luhn() {
        // 업계 표준 테스트 카드 패턴(실제 카드 아님).
        assert_eq!(kinds("카드 4111-1111-1111-1111"), vec![SensitiveKind::Card]);
        assert_eq!(kinds("4111111111111111"), vec![SensitiveKind::Card]);
        assert_eq!(
            kinds("3782 822463 10005"),
            vec![SensitiveKind::Card],
            "아멕스 4-6-5"
        );
    }

    #[test]
    fn card_false_positives() {
        assert!(kinds("4111-1111-1111-1112").is_empty(), "Luhn 불일치");
        assert!(kinds("4111111111111112").is_empty(), "연속형 Luhn 불일치");
        assert!(kinds("1111-1111-1111-1111").is_empty(), "첫 자리·동일 숫자");
        assert!(kinds("1234-5678-9012").is_empty(), "12자리");
    }

    #[test]
    fn detects_email() {
        assert_eq!(
            kinds("메일 user.name+tag@example.com 으로"),
            vec![SensitiveKind::Email]
        );
        assert_eq!(
            kinds("문의: admin@sub.example.co.kr."),
            vec![SensitiveKind::Email],
            "문장 끝 마침표 제외"
        );
    }

    #[test]
    fn email_false_positives() {
        assert!(kinds("user@localhost").is_empty(), "TLD 없음");
        assert!(kinds("a@b.c").is_empty(), "TLD 1자");
        assert!(kinds("@example.com").is_empty(), "로컬 파트 없음");
        assert!(kinds("user..name@example.com").is_empty(), "연속 마침표");
        assert!(kinds("user@-example.com").is_empty(), "라벨 하이픈 시작");
        assert!(kinds("계정 @somehandle 입니다").is_empty());
    }

    #[test]
    fn multiple_kinds_deduped_fixed_order() {
        let text = concat!(
            "a@example.com 과 b@example.org, 전화 010-0000-0000, \
                    키 sk",
            "-Ab3dEf6hIjKlMnOpQrStUvWx"
        );
        assert_eq!(
            kinds(text),
            vec![
                SensitiveKind::ApiKey,
                SensitiveKind::Phone,
                SensitiveKind::Email
            ]
        );
        assert_eq!(labels(text), vec!["API 키", "전화번호", "이메일 주소"]);
        assert!(has_sensitive(text));
    }

    #[test]
    fn counts_per_kind_without_double_counting() {
        // 같은 종류가 여럿이면 개수를 세고, 한 비밀을 겹쳐 잡으면 1건이다.
        let found = detect("전화 010-0000-0000, 010-1111-2222 메일 a@example.com b@example.org");
        let by_kind = |k: SensitiveKind| found.iter().find(|f| f.kind == k).map(|f| f.count);
        assert_eq!(by_kind(SensitiveKind::Phone), Some(2));
        assert_eq!(by_kind(SensitiveKind::Email), Some(2));
        // Bearer + sk- 접두사가 같은 토큰이면 API 키 1건.
        let found = detect(concat!(
            "Authorization: Bear",
            "er sk",
            "-Ab3dEf6hIjKlMnOpQrStUvWx"
        ));
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].count, 1);
        // 서로 다른 키 2개는 2건.
        let found = detect(concat!(
            "sk",
            "-Ab3dEf6hIjKlMnOpQrStUvWx 와 sk",
            "-Zy9xWv8uTsRqPoNmLkJiHgFe"
        ));
        assert_eq!(found[0].count, 2);
        // 카드 2개, 비밀번호 대입 2개.
        let found = detect("4111-1111-1111-1111 3782 822463 10005");
        assert_eq!(by_kind_count(&found, SensitiveKind::Card), Some(2));
        let found = detect("password=abcd1234 api_key=efgh5678ijkl");
        assert_eq!(by_kind_count(&found, SensitiveKind::Password), Some(2));
        // 개인키 블록 2개.
        let found = detect(concat!(
            "-----BE",
            "GIN RSA PRIVATE KEY----- x -----BE",
            "GIN EC PRIVATE KEY-----"
        ));
        assert_eq!(by_kind_count(&found, SensitiveKind::PrivateKey), Some(2));
    }

    fn by_kind_count(found: &[Finding], kind: SensitiveKind) -> Option<usize> {
        found.iter().find(|f| f.kind == kind).map(|f| f.count)
    }

    #[test]
    fn finding_never_contains_original() {
        let secret = concat!("sk", "-Ab3dEf6hIjKlMnOpQrStUvWx");
        let findings = detect(&format!("키 {secret} 전화 010-0000-0000"));
        let debug = format!("{findings:?}");
        assert!(!debug.contains(secret));
        assert!(!debug.contains("Ab3dEf6h"));
        assert!(!debug.contains("010-0000-0000"));
    }

    #[test]
    fn normal_korean_text_is_clean() {
        assert!(kinds("블로그 제목 5개 만들어줘. 2026년 계획도 정리해줘.").is_empty());
        assert!(kinds("").is_empty());
        assert!(!has_sensitive("안녕하세요"));
    }
    #[test]
    fn detects_pem_password_and_jwt() {
        assert_eq!(
            kinds(concat!("-----BE", "GIN RSA PRIVATE KEY-----\nMIIabc")),
            vec![SensitiveKind::PrivateKey]
        );
        assert_eq!(
            kinds("password=hunter2secret"),
            vec![SensitiveKind::Password]
        );
        assert_eq!(kinds("비밀번호: abcdef12"), vec![SensitiveKind::Password]);
        // 실제 구조(header/payload JSON)인 합성 JWT.
        let jwt = concat!("ey", "JhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c");
        assert_eq!(kinds(&format!("토큰 {jwt}")), vec![SensitiveKind::Jwt]);
        // 오탐 방지: 값 없는 설명, 짧은 조각
        assert!(kinds("password 필드를 입력하세요").is_empty());
        assert!(kinds("password=ab").is_empty());
        assert!(kinds("eyJshort.short.short").is_empty());
    }

    #[test]
    fn detects_quoted_secret_key_assignments() {
        // JSON 형태 3건: 키 뒤 닫는 따옴표 + 값 8자 이상이면 감지한다.
        for text in [
            r#"{"api_key": "abcd1234efgh"}"#,
            r#"{'client_secret': 'abcd1234efgh'}"#,
            r#"{"access_token":"abcd1234efgh"}"#,
            "apikey=abcd1234",
            r#""password": "abcd1234""#,
        ] {
            assert_eq!(kinds(text), vec![SensitiveKind::Password], "{text}");
        }
        // 빈값·7자 이하 값·대입 없는 설명문은 감지하지 않는다.
        for text in [
            r#"{"api_key": ""}"#,
            r#"{"client_secret": "abcd123"}"#,
            "api_key 필드에 발급받은 키를 입력하세요",
            "access_token 설명: 토큰을 여기에 넣습니다",
            r#"{"api_key": "여기에 입력"}"#,
        ] {
            assert!(kinds(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn detects_prefix_identifier_and_variant_assignments() {
        // AJ2+BH2: 접두 식별자·camelCase·허용 접미사·표기 변형 우회.
        for text in [
            "DB_PASSWORD=abcd1234",
            "myPassword=abcd1234",
            "user_api_key=abcd1234efgh",
            "password_hash=abcd1234efgh",
            "passwordHash=abcd1234efgh",
            "apiKeyValue=abcd1234efgh",
            "api-key: abcd1234efgh",
            "api key = abcd1234efgh",
            "access token = abcd1234efgh",
            "refresh_token=abcd1234efgh",
            "secret_key=abcd1234efgh",
            "암호: abcd1234",
            "password => abcd1234",
            "pwd=abcd1234efgh",
            "token=abcd1234efghijkl",
        ] {
            assert_eq!(kinds(text), vec![SensitiveKind::Password], "{text}");
        }
        // 경계 없는 합성어·설명 칸·자리표시자는 감지하지 않는다.
        for text in [
            "notpassword=abcd1234",
            "password_hint=abcd1234",
            "password_length=12345678",
            "api_key_id=abcd1234efgh",
            "access_token_type=bearer1234",
            "api_key=your_api_key_here",
            "password=${DB_PASSWORD}",
            "password=********",
            "password=example1234",
            "client_secret=<여기에 입력>",
            "pwd=/home/user/project",
            "secret_question=abcd1234efgh",
        ] {
            assert!(kinds(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn detects_notation_variants_normalized() {
        // 전각·제로폭·곡선 따옴표·점 구분자 표기 변형.
        assert_eq!(
            kinds("ｓｋ－Ａｂ３ｄＥｆ６ｈＩｊＫｌＭｎＯｐＱｒＳｔＵｖＷｘ"),
            vec![SensitiveKind::ApiKey],
            "전각 API 키"
        );
        assert_eq!(
            kinds("pass\u{200b}word=abcd1234"),
            vec![SensitiveKind::Password],
            "제로폭 삽입"
        );
        assert_eq!(
            kinds("password＝“abcd1234”"),
            vec![SensitiveKind::Password],
            "전각 등호·곡선 따옴표"
        );
        assert_eq!(kinds("연락처 010.0000.0000"), vec![SensitiveKind::Phone]);
        assert_eq!(kinds("(010) 0000-0000"), vec![SensitiveKind::Phone]);
        assert_eq!(kinds("82-10-0000-0000"), vec![SensitiveKind::Phone]);
        assert_eq!(kinds("카드 4111.1111.1111.1111"), vec![SensitiveKind::Card]);
        assert_eq!(
            kinds(&rrn("900101", "1234568").replace('-', " ")),
            vec![SensitiveKind::ResidentRegistrationNumber],
            "주민번호 공백 구분자"
        );
        assert_eq!(kinds("메일 user@example.com"), vec![SensitiveKind::Email]);
        assert_eq!(
            kinds("메일 ｕｓｅｒ＠ｅｘａｍｐｌｅ．ｃｏｍ"),
            vec![SensitiveKind::Email],
            "전각 이메일"
        );
    }

    #[test]
    fn detects_expanded_key_shapes() {
        for text in [
            concat!("sk_l", "ive_Ab3dEf6h", "IjKlMnOpQrSt"),
            concat!("whse", "c_Ab3dEf6hIj", "KlMnOpQrStUv"),
            concat!(
                "SG.A",
                "b3dEf6hIjKlMnOpQrStUvWx.Yz0123456",
                "789AbCdEfGhIjKlMnOpQrStUvWxYz0123"
            ),
            concat!("ya29", ".Ab3dEf6hIjKlMnOpQ", "rStUvWxYz0123456789"),
            concat!("npm_", "Ab3dEf6hIjKlMnOpQr", "StUvWxYz0123456789"),
            concat!("ASIA", "IOSFODNN", "7EXAMPLE"),
            concat!("Auth", "orization: Basic dXN", "lcjpwYXNzd29yZDEyMzQ="),
            "Bearer: Ab3dEf6hIjKlMnOpQrStUv",
        ] {
            assert_eq!(kinds(text), vec![SensitiveKind::ApiKey], "{text}");
        }
        // 텔레그램 봇 토큰 형태(숫자:토큰 35자).
        let telegram = format!("123456789:{}", "Ab3dEf6hIjKlMnOpQrStUvWxYz012345678");
        assert_eq!(kinds(&telegram), vec![SensitiveKind::ApiKey]);
        // PGP 개인키 블록·PuTTY 머리글.
        assert_eq!(
            kinds(concat!("-----BE", "GIN PGP PRIVATE KEY BLOCK-----")),
            vec![SensitiveKind::PrivateKey]
        );
        assert_eq!(
            kinds("PuTTY-User-Key-File-2: ssh-rsa"),
            vec![SensitiveKind::PrivateKey]
        );
        // JWT 패딩·빈 서명.
        let jwt_padded = concat!("ey", "JhbGciOiJIUzI1NiJ9.eyJpc3MiOiJ4In0=.c2lnbmF0dXJl");
        assert_eq!(kinds(jwt_padded), vec![SensitiveKind::Jwt]);
        let jwt_none = concat!("ey", "AiYWxnIiA6ICJub25lIiB9.eyJpc3MiOiJ4In0.");
        assert_eq!(kinds(jwt_none), vec![SensitiveKind::Jwt]);
        // 카드 연속형 14·19자리(업계 테스트 패턴·합성 Luhn).
        assert_eq!(kinds("30569309025904"), vec![SensitiveKind::Card]);
        assert_eq!(kinds("6200000000000000000"), vec![SensitiveKind::Card]);
    }

    #[test]
    fn ep2_encoding_bypasses_detected() {
        // 결함1: redaction과 같은 정규화를 탐지기도 공유한다(전부 가짜 패턴).
        for text in [
            "%73%6B%2DAb3dEf6hIjKlMnOpQrStUvWx",           // 퍼센트
            "&#115;&#107;-Ab3dEf6hIjKlMnOpQrStUvWx",       // HTML 엔티티
            "\\u0073\\u006b-Ab3dEf6hIjKlMnOpQrStUvWx",     // 유니코드 이스케이프
            "s\u{301}k-Ab3dEf6hIjKlMnOpQrStUvWx",          // 결합문자
            "\u{1d42c}\u{1d424}-Ab3dEf6hIjKlMnOpQrStUvWx", // 수학 영숫자 𝐬𝐤
            "\u{0455}k-Ab3dEf6hIjKlMnOpQrStUvWx",          // 키릴 동형문자 ѕ
            "s\u{e0073}k-Ab3dEf6hIjKlMnOpQrStUvWx",        // 태그문자 삽입
            "password%3Dhunter2secret",                    // 인코딩된 대입
            "c2stQWIzZEVmNmhJaktsTW5PcFFyU3RVdld4",        // base64 속 API 키
            "cGFzc3dvcmQ9aHVudGVyMnNlY3JldA==",            // base64 속 비밀번호 대입
        ] {
            assert!(has_sensitive(text), "{text}");
        }
    }

    #[test]
    fn ep2_narrative_password_and_case_insensitive_keys() {
        // 결함2 서술형, 결함6 접두 대소문자 무시 + 자리표시자 가드.
        assert_eq!(
            kinds("내 비밀번호는 hunter2secret이다"),
            vec![SensitiveKind::Password]
        );
        assert_eq!(
            kinds("password is hunter2secret"),
            vec![SensitiveKind::Password]
        );
        assert!(
            kinds("비밀번호는 8자 이상이어야 합니다").is_empty(),
            "길이 설명"
        );
        assert!(
            kinds("비밀번호는 비밀이에요").is_empty(),
            "순수 한국어 값은 고지 한계"
        );
        assert_eq!(
            kinds("SK-Ab3dEf6hIjKlMnOpQrStUvWx"),
            vec![SensitiveKind::ApiKey]
        );
        assert_eq!(
            kinds("GHP_Ab3dEf6hIjKlMnOpQrStUvWxYz0123"),
            vec![SensitiveKind::ApiKey]
        );
        assert!(
            kinds("SK-exampleexampleexample12").is_empty(),
            "자리표시자 가드"
        );
        assert!(
            kinds("SK-a1a1a1a1a1a1a1a1a1a1a1").is_empty(),
            "반복 패턴 가드"
        );
    }

    #[test]
    fn ep2_card_brands_lengths_and_phone_holes() {
        // 결함4: Mastercard 2시리즈·Mir·Troy, 연속 13/17/18, 4-4-4-1.
        for text in [
            "2223-0000-0000-0007",
            "2201-0000-0000-0003",
            "9792-0000-0000-0003",
            "4000000000006",
            "62123456789012347",
            "620000000000000005",
            "4000-0000-0000-6",
        ] {
            assert_eq!(kinds(text), vec![SensitiveKind::Card], "{text}");
        }
        assert!(kinds("2223-0000-0000-0008").is_empty(), "Luhn 불일치");
        assert!(kinds("9000-0000-0000-0003").is_empty(), "브랜드 대역 밖");
        // 결함7: +82 0 유지·지역형·연속 지역번호·대표번호·080/050/060.
        for text in [
            "+82 010-0000-0000",
            "+82-010-0000-0000",
            "+82 31-000-0000",
            "+82 2-000-0000",
            "82-010-0000-0000",
            "0310000000",
            "020000000",
            "1588-0000",
            "1544-0000",
            "080-000-0000",
            "0505-0000-0000",
            "060-000-0000",
            "08000000000",
        ] {
            assert_eq!(kinds(text), vec![SensitiveKind::Phone], "{text}");
        }
        assert!(kinds("1234-5678").is_empty());
        assert!(kinds("2026-12-19").is_empty(), "날짜");
    }

    #[test]
    fn ep2_private_key_age_wireguard_and_label() {
        // 결함9: 라벨은 "개인키", AGE·WireGuard 라벨형 탐지.
        assert_eq!(SensitiveKind::PrivateKey.label(), "개인키");
        let age = format!(
            "AGE-SECRET-KEY-1{}",
            &"QPZRY9X8GF2TVDW0S3JN54KHCE6MUA7L".repeat(2)[..58]
        );
        assert_eq!(kinds(&age), vec![SensitiveKind::PrivateKey]);
        let wg = format!(
            "PrivateKey = {}=",
            "Ab3dEf6hIjKlMnOpQrStUvWxYz0123456789AbCdEfG"
        );
        assert_eq!(kinds(&wg), vec![SensitiveKind::PrivateKey], "{wg}");
        assert!(kinds("PrivateKey = 짧음").is_empty());
    }

    #[test]
    fn ep2_jwt_structure_not_prefix() {
        // 결함5: eyJ로 시작하지 않는 header(공백 포함 JSON)도 구조로 잡고,
        // JSON이 아닌 3조각은 거른다.
        assert_eq!(
            kinds(concat!("ey", "AiYWxnIiA6ICJub25lIiB9.eyJpc3MiOiJ4In0.")),
            vec![SensitiveKind::Jwt]
        );
        assert!(
            kinds("aaaaaaaaaa.bbbbbbbbbb.cccccccccc").is_empty(),
            "JSON 아님"
        );
        assert!(kinds("파일명 aaaa.bbbb.cccc 입니다").is_empty());
        assert!(kinds("버전 1.22.333 릴리스").is_empty());
    }

    #[test]
    fn benign_corpus_false_positive_count() {
        // 오탐 수치 확인(AJ2+BH2): 일상·개발 문장 코퍼스에서 감지 0건이어야 한다.
        let benign = [
            "블로그 제목 5개 만들어줘. 2026년 계획도 정리해줘.",
            "버전 0.6.6에서 1.2.3으로 올렸고 날짜는 2026.12.19입니다.",
            "모델명은 gpt-oss-120b, 컨텍스트는 128k입니다.",
            "password 필드를 입력하세요. 비밀번호는 8자 이상이어야 합니다.",
            "api_key 발급 방법은 도움말을 보세요.",
            concat!("task", "-management-1234567890abcdefgh 일정 정리"),
            "회의는 10.30에 시작하고 12.00에 끝납니다.",
            "주문번호 1234567890123 배송 조회",
            "파일 크기 4111.1111.1111 바이트 아님",
            "전화 상담 시간은 평일 9시부터 18시까지입니다.",
            "secret 레시피와 token 경제를 설명해줘",
            "pwd 명령어로 현재 폴더를 확인하세요",
            "basic 사용법과 bearer 토큰 개념을 설명해줘",
            "버전 태그 v1.2.3.4 릴리스 노트",
            "가격은 12,000원이고 할인은 10%입니다.",
            "좌표 37.5665, 126.9780 서울 시청",
            "git 커밋 해시 abcdef1234567890abcdef1234567890abcdef12",
            "UUID 123e4567-e89b-12d3-a456-426614174000 예시",
            "회의실 010호, 내선 0000번으로 연락하세요",
            "카드 결제 수수료는 3.4%입니다.",
            "대표번호 안내 문구를 다듬어줘. 1588 같은 번호 형식 설명",
            "비밀번호는 8자 이상, 특수문자를 포함해 주세요.",
            "인코딩은 UTF-8로 저장하고 퍼센트 표기는 50%입니다.",
            "파일명 report.final.v2.txt 를 정리해줘",
            "회의실 2201호와 9792번 좌석을 예약해줘",
            "주문번호 2223000000000008 배송 조회",
        ];
        let false_positives: Vec<&&str> =
            benign.iter().filter(|text| has_sensitive(text)).collect();
        assert_eq!(
            false_positives.len(),
            0,
            "오탐 {}/{}건: {false_positives:?}",
            false_positives.len(),
            benign.len()
        );
    }

    #[test]
    fn long_digit_run_completes_quickly() {
        // 숫자 10만 자 연속 + 구분자 그룹 반복: 구간 내부 시작점마다
        // 길이를 재계산하면 이차 시간이 된다. DT2: 상한 10초는 성능
        // 기준이 아니라 이차 회귀(수십 초)만 잡는 가드다. 느린 CI
        // 러너의 환경 편차로 플레이크가 되지 않게 여유를 둔다
        // (선형이면 수 ms 수준).
        let started = std::time::Instant::now();
        assert!(kinds(&"1".repeat(100_000)).is_empty());
        assert!(kinds(&"1111-".repeat(25_000)).is_empty());
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "긴 숫자 입력 검사가 너무 느림: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn repeated_api_key_prefix_completes_quickly() {
        // sk-/bearer 반복: 접미사 전체를 후보마다 재스캔하면 이차 시간이 된다.
        // 상한 10초 사유는 위 시험과 같다(이차 회귀 가드, 성능 기준 아님).
        let started = std::time::Instant::now();
        assert!(kinds(&"sk-".repeat(50_000)).is_empty());
        assert!(kinds(&"bearer ".repeat(20_000)).is_empty());
        assert!(kinds(&concat!("sk", "-aaaaaaaaaaaaaaaaaaaa ").repeat(5_000)).is_empty());
        assert!(
            started.elapsed() < std::time::Duration::from_secs(10),
            "접두사 반복 입력 검사가 너무 느림: {:?}",
            started.elapsed()
        );
    }

    #[test]
    fn ev2_multi_layer_encoding_detected() {
        // 결함1: 4~7중 인코딩도 탐지한다(전부 가짜 패턴).
        let secret = concat!("sk", "-Ab3dEf6hIjKlMnOpQrStUvWx");
        let percent_once =
            |text: &str| -> String { text.bytes().map(|b| format!("%{b:02X}")).collect() };
        let mut encoded = secret.to_string();
        for _ in 0..7 {
            encoded = percent_once(&encoded);
        }
        assert_eq!(kinds(&encoded), vec![SensitiveKind::ApiKey], "7중 퍼센트");
        let mut encoded4 = secret.to_string();
        for _ in 0..4 {
            encoded4 = percent_once(&encoded4);
        }
        assert_eq!(kinds(&encoded4), vec![SensitiveKind::ApiKey], "4중 퍼센트");
        // 엔티티 겹침: &#115;의 &를 &amp;로 3번 더 감싼다.
        let mut entity = "&#115;&#107;-Ab3dEf6hIjKlMnOpQrStUvWx".to_string();
        for _ in 0..3 {
            entity = entity.replace('&', "&amp;");
        }
        assert_eq!(kinds(&entity), vec![SensitiveKind::ApiKey], "4중 엔티티");
        // 유니코드 이스케이프 겹침: 역슬래시를 \u005c로 감싼다.
        let mut escape = r"\u0073\u006b-Ab3dEf6hIjKlMnOpQrStUvWx".to_string();
        for _ in 0..3 {
            escape = escape.replace('\\', r"\u005c");
        }
        assert_eq!(
            kinds(&escape),
            vec![SensitiveKind::ApiKey],
            "4중 이스케이프"
        );
        // 거대 입력에서도 정규화가 폭주하지 않는다(작업량 상한).
        let started = std::time::Instant::now();
        let _ = kinds(&"%25".repeat(50_000));
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn ev2_homoglyph_variants_detected() {
        // 결함2: 키릴 к·수학 script/fraktur/double-struck·괄호문자·
        // small-cap·아랍숫자 전화·원문자 0.
        for text in [
            "s\u{043a}-Ab3dEf6hIjKlMnOpQrStUvWx",
            "\u{1d4c8}\u{1d4c0}-Ab3dEf6hIjKlMnOpQrStUvWx",
            "\u{1d530}\u{1d528}-Ab3dEf6hIjKlMnOpQrStUvWx",
            "\u{1d564}\u{1d55c}-Ab3dEf6hIjKlMnOpQrStUvWx",
            "\u{24ae}\u{24a6}-Ab3dEf6hIjKlMnOpQrStUvWx",
            "\u{a731}\u{1d0b}-Ab3dEf6hIjKlMnOpQrStUvWx",
        ] {
            assert_eq!(kinds(text), vec![SensitiveKind::ApiKey], "{text}");
        }
        assert_eq!(
            kinds("\u{0660}\u{0661}\u{0660}-\u{0660}\u{0660}\u{0660}\u{0660}-\u{0660}\u{0660}\u{0660}\u{0660}"),
            vec![SensitiveKind::Phone],
            "아랍숫자 전화"
        );
        assert_eq!(
            kinds("\u{24ea}\u{2460}\u{24ea}-\u{24ea}\u{24ea}\u{24ea}\u{24ea}-\u{24ea}\u{24ea}\u{24ea}\u{24ea}"),
            vec![SensitiveKind::Phone],
            "원문자 0 전화"
        );
    }

    #[test]
    fn ev2_jwt_surrounding_segments_and_header_padding() {
        // 결함4: 앞뒤 점 구간이 붙어도, 헤더에 패딩이 있어도 탐지한다.
        let jwt = concat!("ey", "JhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c");
        assert_eq!(kinds(&format!("x.{jwt}")), vec![SensitiveKind::Jwt]);
        assert_eq!(kinds(&format!("{jwt}.txt")), vec![SensitiveKind::Jwt]);
        assert_eq!(
            kinds(concat!(
                "ey",
                "JhbGciOiJIUzI1NiJ9==.eyJpc3MiOiJ4In0.c2lnbmF0dXJl"
            )),
            vec![SensitiveKind::Jwt],
            "헤더 패딩"
        );
        assert!(kinds("report.final.v2.txt").is_empty(), "파일명 오탐 가드");
    }

    #[test]
    fn ev2_base64_scope_limits_documented() {
        // 결함5: 단일 base64는 탐지하고, 이중·줄분할·hex는 고지된
        // 탐지 범위 밖이다(화면 고지 문구와 같은 기준).
        assert!(has_sensitive("c2stQWIzZEVmNmhJaktsTW5PcFFyU3RVdld4"));
        assert!(!has_sensitive(
            "YzJzdFFXSXpaRVZtTm1oSmFrdHNUVzVQY0ZGeVUzUlZkbGQ0"
        ));
        assert!(!has_sensitive("c2stQWIzZEVmNmhJ\naKtsTW5PcFFyU3RVdld4"));
        assert!(!has_sensitive(
            "736b2d4162336445663668496a4b6c4d6e4f705172537455765778"
        ));
    }

    #[test]
    fn ev2_password_and_key_gaps_and_false_positives() {
        // 결함6 누락 보강.
        for text in [
            "password:\n  hunter2secret",
            "password:\n  - hunter2secret",
            "password was hunter2secret",
            "password is correcthorse",
            "비밀번호는 correcthorse이다",
            concat!("sk", "-Ab3dexampleEf6hIjKlMnOpQrStUv"),
            concat!("sk", "-Ab3dxxxxEf6hIjKlMnOpQrStUvWx"),
            concat!("sk", "-Ab3d000000Ef6hIjKlMnOpQrStUv"),
            concat!("sk", "-AbCdEfGhIjKlMnOpQrStUvWx"),
            "passwordHASH=abcd1234",
        ] {
            assert!(has_sensitive(text), "{text}");
        }
        // 결함6 오탐 축소.
        for text in [
            "bearer Internationalization 개념을 설명해줘",
            "password is important123",
            "비밀번호는 중요123합니다",
            "password:\n설명문입니다",
            concat!("sk", "-abcdefghijklmnopqrstuvwxyz"),
        ] {
            assert!(kinds(text).is_empty(), "{text}");
        }
    }
}
