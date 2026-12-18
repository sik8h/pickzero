//! 민감정보 감지 순수 로직(2단계 레인C).
//!
//! 프롬프트를 외부 업체로 보내기 전 경고하기 위한 감지기다.
//! 반환값은 종류와 라벨뿐이며, 원문·위치·일부 조각도 돌려주지 않는다.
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
            SensitiveKind::PrivateKey => "개인키(PEM)",
            SensitiveKind::Password => "비밀번호로 보이는 내용",
            SensitiveKind::Jwt => "JWT 토큰",
            SensitiveKind::ResidentRegistrationNumber => "주민등록번호 형식",
            SensitiveKind::Phone => "전화번호",
            SensitiveKind::Card => "카드번호",
            SensitiveKind::Email => "이메일 주소",
        }
    }
}

/// 감지 결과 1건. 원문 정보는 담지 않는다.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Finding {
    pub kind: SensitiveKind,
    pub label: &'static str,
}

impl Finding {
    fn new(kind: SensitiveKind) -> Self {
        Self {
            kind,
            label: kind.label(),
        }
    }
}

/// 텍스트에서 민감정보 종류를 찾는다. 같은 종류는 한 번만,
/// 고정 순서(API 키 → 주민등록번호 → 전화번호 → 카드번호 → 이메일)로 반환한다.
pub fn detect(text: &str) -> Vec<Finding> {
    let bytes = text.as_bytes();
    type CheckFn = fn(&[u8]) -> bool;
    let checks: [(SensitiveKind, CheckFn); 8] = [
        (SensitiveKind::ApiKey, has_api_key),
        (SensitiveKind::PrivateKey, has_private_key),
        (SensitiveKind::Password, has_password_assignment),
        (SensitiveKind::Jwt, has_jwt),
        (
            SensitiveKind::ResidentRegistrationNumber,
            has_resident_registration_number,
        ),
        (SensitiveKind::Phone, has_phone),
        (SensitiveKind::Card, has_card),
        (SensitiveKind::Email, has_email),
    ];
    checks
        .into_iter()
        .filter(|(_, check)| check(bytes))
        .map(|(kind, _)| Finding::new(kind))
        .collect()
}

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

/// 숫자 그룹들을 읽는다. 구분자는 '-' 또는 ' ' 하나로 통일돼야 한다.
/// 반환: (그룹별 (시작, 끝), 마지막 그룹 끝 위치, 구분자)
fn parse_digit_groups(bytes: &[u8], start: usize, max_groups: usize) -> Option<DigitGroups> {
    if start >= bytes.len() || !is_digit(bytes[start]) {
        return None;
    }
    let mut groups = Vec::new();
    let mut pos = start;
    let mut separator: Option<u8> = None;
    loop {
        let len = digit_run_len(bytes, pos);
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
            && (bytes[pos] == b'-' || bytes[pos] == b' ')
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

/// 후보 뒤에 '-숫자'가 이어지면 더 긴 숫자열의 일부로 보고 제외한다.
/// (공백 뒤 숫자는 문장 경계일 수 있어 제외 사유로 삼지 않는다.)
fn hyphen_digit_after(bytes: &[u8], end: usize) -> bool {
    end + 1 < bytes.len() && bytes[end] == b'-' && is_digit(bytes[end + 1])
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
];

fn is_token_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'-' || b == b'_'
}

fn has_api_key(bytes: &[u8]) -> bool {
    for start in 0..bytes.len() {
        // 접두사 앞에 영숫자·'_'·'-'가 붙어 있으면 다른 단어의 일부다.
        // (예: "task-management-..." 안의 "sk-"는 키가 아니다.)
        if start > 0 {
            let prev = bytes[start - 1];
            if prev.is_ascii_alphanumeric() || prev == b'_' || prev == b'-' {
                continue;
            }
        }
        for (prefix, min_suffix) in API_KEY_PREFIXES {
            if bytes[start..].starts_with(prefix.as_bytes()) {
                let suffix_start = start + prefix.len();
                let mut end = suffix_start;
                while end < bytes.len() && is_token_char(bytes[end]) {
                    end += 1;
                }
                let suffix = &bytes[suffix_start..end];
                // 길이 + 숫자·영문 혼합을 요구해 자리표시자·예시
                // 문자열의 오탐을 줄인다.
                if suffix.len() >= *min_suffix
                    && suffix.iter().any(|b| b.is_ascii_digit())
                    && suffix.iter().any(|b| b.is_ascii_alphabetic())
                {
                    return true;
                }
            }
        }
        // AWS 액세스 키 ID: AKIA + 대문자/숫자 16자.
        if bytes[start..].starts_with(b"AKIA") {
            let suffix = &bytes[start + 4..];
            if suffix.len() >= 16
                && suffix[..16]
                    .iter()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
                && (suffix.len() == 16 || !suffix[16].is_ascii_alphanumeric())
            {
                return true;
            }
        }
        // Authorization: Bearer <긴 토큰>
        if bytes[start..].len() >= 6 && bytes[start..start + 6].eq_ignore_ascii_case(b"bearer") {
            let mut pos = start + 6;
            if pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
                while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
                    pos += 1;
                }
                let token_start = pos;
                while pos < bytes.len()
                    && (is_token_char(bytes[pos]) || bytes[pos] == b'.' || bytes[pos] == b'~')
                {
                    pos += 1;
                }
                let token = &bytes[token_start..pos];
                if token.len() >= 20
                    && token.iter().any(|b| b.is_ascii_digit())
                    && token.iter().any(|b| b.is_ascii_alphabetic())
                {
                    return true;
                }
            }
        }
    }
    false
}

// ---------- 개인키(PEM)·비밀번호 대입·JWT ----------

fn has_private_key(bytes: &[u8]) -> bool {
    // -----BEGIN ... PRIVATE KEY----- (RSA/EC/OPENSSH/PGP 등 접두 포함)
    let text = String::from_utf8_lossy(bytes).to_ascii_uppercase();
    text.contains("-----BEGIN") && text.contains("PRIVATE KEY-----")
}

fn has_password_assignment(bytes: &[u8]) -> bool {
    // password=값 / passwd: 값 / 비밀번호=값 형태. 값이 4자 이상일 때만.
    let text = String::from_utf8_lossy(bytes);
    let lower = text.to_lowercase();
    for key in ["password", "passwd", "비밀번호"] {
        let mut search_from = 0;
        while let Some(rel) = lower[search_from..].find(key) {
            let key_start = search_from + rel;
            // 더 긴 식별자(mypassword 등)의 일부면 건너뛴다.
            if key_start > 0 {
                let prev = lower[..key_start].chars().next_back().unwrap_or(' ');
                if prev.is_ascii_alphanumeric() || prev == '_' {
                    search_from = key_start + key.len();
                    continue;
                }
            }
            let after_key = key_start + key.len();
            let rest = &lower[after_key..];
            let rest = rest.trim_start_matches([' ', '\t']);
            if let Some(value) = rest.strip_prefix('=').or_else(|| rest.strip_prefix(':')) {
                let value = value.trim_start_matches([' ', '\t', '"', '\'']);
                let value_len = value
                    .chars()
                    .take_while(|c| {
                        !c.is_whitespace() && *c != '"' && *c != '\'' && *c != ';' && *c != ','
                    })
                    .count();
                if value_len >= 4 {
                    return true;
                }
            }
            search_from = after_key;
        }
    }
    false
}

fn has_jwt(bytes: &[u8]) -> bool {
    // eyJ로 시작하는 base64url 3조각(header.payload.signature), 각 조각 10자 이상.
    let is_b64url = |b: u8| b.is_ascii_alphanumeric() || b == b'-' || b == b'_';
    for start in 0..bytes.len().saturating_sub(2) {
        if &bytes[start..start + 3] != b"eyJ" || !boundary_before(bytes, start) {
            continue;
        }
        let mut pos = start;
        let mut segments = 0;
        loop {
            let seg_start = pos;
            while pos < bytes.len() && is_b64url(bytes[pos]) {
                pos += 1;
            }
            if pos - seg_start < 10 {
                break;
            }
            segments += 1;
            if segments == 3 {
                return true;
            }
            if pos < bytes.len() && bytes[pos] == b'.' {
                pos += 1;
            } else {
                break;
            }
        }
    }
    false
}

// ---------- 주민등록번호 형식 ----------

fn has_resident_registration_number(bytes: &[u8]) -> bool {
    for start in 0..bytes.len() {
        if !is_digit(bytes[start]) || !boundary_before(bytes, start) {
            continue;
        }
        // 하이픈형: 생년월일 6자리-성별자리 포함 7자리
        if start + 14 <= bytes.len()
            && digit_run_len(bytes, start) == 6
            && bytes[start + 6] == b'-'
            && digit_run_len(bytes, start + 7) == 7
            && !hyphen_digit_after(bytes, start + 14)
        {
            let mut digits = [0u8; 13];
            digits[..6].copy_from_slice(&bytes[start..start + 6]);
            digits[6..].copy_from_slice(&bytes[start + 7..start + 14]);
            if valid_rrn(&digits, false) {
                return true;
            }
        }
        // 연속 13자리: 주문번호 등과 겹치기 쉬워 체크섬까지 맞아야 인정한다.
        if digit_run_len(bytes, start) == 13 {
            let mut digits = [0u8; 13];
            digits.copy_from_slice(&bytes[start..start + 13]);
            if valid_rrn(&digits, true) {
                return true;
            }
        }
    }
    false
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

fn has_phone(bytes: &[u8]) -> bool {
    for start in 0..bytes.len() {
        // 국제표기 +82 10-XXXX-XXXX (+82 뒤 0 생략형만)
        if bytes[start] == b'+' && bytes[start..].starts_with(b"+82") {
            let mut pos = start + 3;
            if pos < bytes.len() && (bytes[pos] == b'-' || bytes[pos] == b' ') {
                pos += 1;
            }
            if let Some((groups, end, _)) = parse_digit_groups(bytes, pos, 3) {
                if groups.len() == 3
                    && group_str(bytes, groups[0]) == b"10"
                    && (3..=4).contains(&(groups[1].1 - groups[1].0))
                    && groups[2].1 - groups[2].0 == 4
                    && !hyphen_digit_after(bytes, end)
                {
                    return true;
                }
            }
            continue;
        }
        if !is_digit(bytes[start]) || !boundary_before(bytes, start) {
            continue;
        }
        // 연속 11자리 휴대폰(010 등). 지역번호 연속형은 오탐이 많아 제외.
        if digit_run_len(bytes, start) == 11 && MOBILE_PREFIXES.contains(&&bytes[start..start + 3])
        {
            return true;
        }
        // 구분자형: 휴대폰/서울(02)/지역번호(0XX·070)
        if let Some((groups, end, _)) = parse_digit_groups(bytes, start, 3) {
            if groups.len() == 3 && !hyphen_digit_after(bytes, end) {
                let first = group_str(bytes, groups[0]);
                let second_len = groups[1].1 - groups[1].0;
                let third_len = groups[2].1 - groups[2].0;
                let known_prefix = MOBILE_PREFIXES.contains(&first)
                    || first == b"02"
                    || AREA_CODES.contains(&first);
                if known_prefix && (3..=4).contains(&second_len) && third_len == 4 {
                    return true;
                }
            }
        }
    }
    false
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

fn valid_card_digits(digits: &[u8]) -> bool {
    (13..=19).contains(&digits.len())
        && (b'3'..=b'6').contains(&digits[0])
        && !digits.iter().all(|d| *d == digits[0])
        && luhn_ok(digits)
}

fn has_card(bytes: &[u8]) -> bool {
    for start in 0..bytes.len() {
        if !is_digit(bytes[start]) || !boundary_before(bytes, start) {
            continue;
        }
        // 연속형은 15/16자리만(13자리 연속은 주민번호·주문번호와 겹침).
        let run = digit_run_len(bytes, start);
        if (run == 15 || run == 16) && valid_card_digits(&bytes[start..start + run]) {
            return true;
        }
        // 구분자형: 4-4-4-4, 4-6-5(아멕스), 4-6-4, 4-4-4-4-3 등.
        if let Some((groups, _, _)) = parse_digit_groups(bytes, start, 5) {
            if groups.len() >= 3 {
                // 뒤에 숫자 그룹이 더 붙은 경우를 위해 긴 후보부터 본다.
                for take in (3..=groups.len()).rev() {
                    let candidate = &groups[..take];
                    let end = candidate[take - 1].1;
                    if hyphen_digit_after(bytes, end) {
                        continue;
                    }
                    let lens: Vec<usize> = candidate.iter().map(|g| g.1 - g.0).collect();
                    let shape_ok = lens[0] == 4
                        && lens[1..take - 1].iter().all(|l| *l == 4 || *l == 6)
                        && (3..=5).contains(&lens[take - 1]);
                    if !shape_ok {
                        continue;
                    }
                    let digits: Vec<u8> = candidate
                        .iter()
                        .flat_map(|g| bytes[g.0..g.1].iter().copied())
                        .collect();
                    if valid_card_digits(&digits) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

// ---------- 이메일 ----------

fn has_email(bytes: &[u8]) -> bool {
    for at in 0..bytes.len() {
        if bytes[at] != b'@' {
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
            return true;
        }
    }
    false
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
            kinds("키: sk-Ab3dEf6hIjKlMnOpQrStUvWx"),
            vec![SensitiveKind::ApiKey]
        );
        assert_eq!(
            kinds("gsk_Ab3dEf6hIjKlMnOpQrStUvWxYz0123456789"),
            vec![SensitiveKind::ApiKey]
        );
        assert_eq!(
            kinds("AIzaSyAb3dEf6hIjKlMnOpQrStUvWxYz0123"),
            vec![SensitiveKind::ApiKey]
        );
        assert_eq!(
            kinds("Authorization: Bearer Ab3dEf6hIjKlMnOpQrStUv"),
            vec![SensitiveKind::ApiKey]
        );
        assert_eq!(kinds("AKIAIOSFODNN7EXAMPLE"), vec![SensitiveKind::ApiKey]);
    }

    #[test]
    fn api_key_false_positives() {
        assert!(kinds("sk-short").is_empty());
        assert!(
            kinds("sk-aaaaaaaaaaaaaaaaaaaaaaaa").is_empty(),
            "숫자 없는 자리표시자"
        );
        assert!(kinds("task-management-1234567890abcdefgh").is_empty());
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
        let text = "a@example.com 과 b@example.org, 전화 010-0000-0000, \
                    키 sk-Ab3dEf6hIjKlMnOpQrStUvWx";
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
    fn finding_never_contains_original() {
        let secret = "sk-Ab3dEf6hIjKlMnOpQrStUvWx";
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
            kinds("-----BEGIN RSA PRIVATE KEY-----\nMIIabc"),
            vec![SensitiveKind::PrivateKey]
        );
        assert_eq!(
            kinds("password=hunter2secret"),
            vec![SensitiveKind::Password]
        );
        assert_eq!(kinds("비밀번호: abcdef12"), vec![SensitiveKind::Password]);
        let jwt = format!(
            "eyJ{}.{}.{}",
            "a".repeat(12),
            "b".repeat(12),
            "c".repeat(12)
        );
        assert_eq!(kinds(&format!("토큰 {jwt}")), vec![SensitiveKind::Jwt]);
        // 오탐 방지: 값 없는 설명, 짧은 조각
        assert!(kinds("password 필드를 입력하세요").is_empty());
        assert!(kinds("password=ab").is_empty());
        assert!(kinds("eyJshort.short.short").is_empty());
    }
}
