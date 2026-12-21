//! IPC 오류 규약: 실패는 `Err("CODE:한국어메시지")` 문자열로 반환한다. (CONTRACT.md)
//!
//! 코드 목록의 단일 원본은 아래 `ERROR_CODES`다. 프론트 `src/contract.ts`의
//! `ERROR_CODES`와 같은 집합이어야 하며, `app/scripts/check_ipc_types.py`가
//! 양쪽 목록과 실제 사용처(Rust·프론트 리터럴)를 기계 대조한다.
//! 새 코드를 추가할 때는 이 목록·contract.ts·CONTRACT.md를 함께 갱신한다.
//! 화면 분기는 접두사 코드로만 하고, 콜론 뒤 한국어 메시지는 표시용이다.

pub type ApiResult<T> = Result<T, String>;

/// IPC 오류 코드 전체 목록(알파벳순). 프론트 contract.ts와 동일 집합 유지.
pub const ERROR_CODES: &[&str] = &[
    "ANSWER_TOO_LARGE",
    "BILLING_CONFIRM_REQUIRED",
    "CANCELLED",
    "CONFIRM_REQUIRED",
    "COST_GUARD_BLOCKED",
    "DEVELOPER_MODE_REQUIRED",
    "EMPTY_RESPONSE",
    "INTERNAL",
    "INVALID_INPUT",
    "KEY_INVALID",
    "MANIFEST_FALLBACK",
    "MCP_UNVERIFIED",
    "MOCK_MODE_BLOCKED",
    "NETWORK",
    "NOT_CONNECTED",
    "PARTIAL_RESPONSE",
    "PAYMENT_REQUIRED",
    "PROVIDER_ERROR",
    "QUOTA_EXCEEDED",
    "SENSITIVE_CONFIRM_REQUIRED",
    "SESSION_BUSY",
    "SESSION_LIMIT",
    "SKILL_INVALID_ENCODING",
    "SKILL_NOT_FOUND",
    "SKILL_PATH_BLOCKED",
    "SKILL_READ_FAILED",
    "SKILL_ROOT_NOT_FOUND",
    "SKILL_TOO_LARGE",
    "STREAM_LIMIT",
    "TIMEOUT",
];

/// 등록된 IPC 오류 코드인지 확인한다.
/// 미등록 코드는 `err`가 런타임에 INTERNAL로 강등하고, 검사 스크립트도 잡는다.
pub fn is_known_code(code: &str) -> bool {
    ERROR_CODES.contains(&code)
}

/// 미등록 오류 코드를 INTERNAL로 강등한다(DI2). err() 문자열 경로와
/// Attempt.error_code 구조화 경로가 같은 강등 규칙을 쓰게 하는
/// 단일 지점이다. 한쪽만 강등하면 구조화 필드로 미등록 코드가
/// 그대로 나가 프론트 분기가 깨진다.
pub fn normalize_error_code(code: &str) -> &str {
    if is_known_code(code) {
        code
    } else {
        "INTERNAL"
    }
}

/// 화면 표시용 메시지 최대 길이(문자 수). 내부 오류 원문이 길게 새지 않게 자른다.
pub const MAX_ERROR_MESSAGE_CHARS: usize = 500;

/// 표시용 공통 redaction(AD2): 업체 원문 오류·내부 오류에 섞인 비밀·
/// 개인정보를 화면·기록으로 내보내기 전에 지운다. 현재 키 정확 일치만
/// 지우던 기존 방식은 부분 마스킹 키·다른 업체 키·이메일·계정ID·
/// URL 쿼리(키가 쿼리에 실리는 업체)가 그대로 새는 구멍이 있었다.
/// - api_key 정확 일치, Bearer 토큰, 라벨(api_key/token/secret 등) 값
/// - 알려진 키 접두사(sk-/AIza/ghp_/xox*-/hf_/xai-/pplx-/nvapi- 등)와
///   부분 마스킹 토큰(sk-...abcd, ****1234), JWT, 긴 16진수·UUID
/// - 이메일, URL 사용자정보·쿼리·프래그먼트, account/org/project/user id 값
///   모델명·업체명·일반 한국어 문구는 건드리지 않는다(토큰 단위 판정).
pub fn redact_sensitive(text: &str, api_key: Option<&str>) -> String {
    // 서식 문자(제로폭·양방향 제어 등)를 패턴 검사보다 먼저 지운다(BD2).
    // 뒤에 지우면 `sk-<제로폭>abcd`처럼 토큰이 쪼개져 패턴을 피한 뒤
    // 화면에서는 이어 붙어 보이는 우회가 된다.
    let stripped: String = text.chars().filter(|c| !is_format_char(*c)).collect();
    // 인코딩 우회 정규화(EK2): 퍼센트·HTML 엔티티·유니코드 이스케이프
    // (\uXXXX)·전각·수학 영숫자·동형이의 문자·결합 문자를 ASCII
    // 형태로 되돌린 판정본으로 검사한다. 정규화본에서 비밀이
    // 잡히면 그 결과(마스킹본)를 내고, 잡히지 않으면 원문을 그대로
    // 돌려줘 전각·퍼센트 표기 일반 문구를 망가뜨리지 않는다.
    let normalized = normalize_encoded(&stripped);
    let mut s = match api_key {
        Some(key) if !key.trim().is_empty() => {
            let key: String = key.trim().chars().filter(|c| !is_format_char(*c)).collect();
            let key = normalize_encoded(&key);
            if key.is_empty() {
                normalized.clone()
            } else {
                normalized.replace(&key, "[키 제거]")
            }
        }
        _ => normalized.clone(),
    };
    s = redact_urls(&s);
    s = redact_query_params(&s);
    s = redact_labeled_values(&s);
    s = redact_emails(&s);
    s = redact_spaced_tokens(&s);
    s = redact_base64_tokens(&s);
    s = redact_tokens(&s);
    if s != normalized {
        s
    } else {
        stripped
    }
}

/// 인코딩·표기 변형을 ASCII 판정본으로 되돌린다(EK2). 4~7중
/// 인코딩(퍼센트·엔티티·유니코드 이스케이프를 겹친 형태)까지
/// 잡도록 최대 8회 반복한다(EV2 결함1). 변화가 없으면 조기
/// 종료하고, 총 작업량은 입력 길이의 8배이되 절대 상한
/// 4,194,304바이트 처리분으로 묶어 거대 입력에서도 CPU가
/// 폭주하지 않는다. 디코딩은 길이를 늘리지 않으므로 라운드마다
/// 처리량은 단조 감소한다.
/// 탐지기(sensitive.rs)와 공유하는 인코딩 정규화(EP2 결함1): redaction만
/// 풀고 탐지기는 못 풀면 인코딩한 비밀이 무경고로 전송된다.
pub(crate) fn normalize_encoded(text: &str) -> String {
    const MAX_ROUNDS: usize = 8;
    const MAX_TOTAL_WORK: usize = 4_194_304;
    let mut budget = text.len().saturating_mul(MAX_ROUNDS).min(MAX_TOTAL_WORK);
    let mut current = text.to_string();
    for round in 0..MAX_ROUNDS {
        if round > 0 && !current.contains(['%', '&', '\\']) {
            break;
        }
        if current.len() > budget {
            break;
        }
        budget -= current.len();
        let next = normalize_once(&current);
        if next == current {
            break;
        }
        current = next;
    }
    current
}

/// base64로 감싼 비밀 토큰을 마스킹한다(EV2 결함5): 탐지기
/// (sensitive.rs)가 단일 base64 속 비밀을 경고하는데 redaction이
/// 그대로 내보내면 오류 에코로 노출되는 비대칭이 생긴다.
/// 탐지기와 같은 가드(길이 24~8192·혼합/표식·인쇄 가능 UTF-8)로
/// 풀어 안쪽이 탐지될 때만 토큰 전체를 지운다. 이중 base64는
/// 안쪽 검사에서 다시 풀지 않으므로 탐지 범위 밖 고지와 같다.
fn redact_base64_tokens(text: &str) -> String {
    let bytes = text.as_bytes();
    let is_b64 = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_' | b'=');
    let mut out = String::with_capacity(text.len());
    let mut start = 0;
    while start < bytes.len() {
        if !is_b64(bytes[start]) {
            let ch = text[start..].chars().next().unwrap();
            out.push(ch);
            start += ch.len_utf8();
            continue;
        }
        let mut end = start;
        while end < bytes.len() && is_b64(bytes[end]) {
            end += 1;
        }
        let token = &text[start..end];
        if crate::sensitive::base64_token_contains_sensitive(token.as_bytes()) {
            out.push_str("[키 제거]");
        } else {
            out.push_str(token);
        }
        start = end;
    }
    out
}

fn normalize_once(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        let c = chars[i];
        // 퍼센트 인코딩: 연속 %XX 바이트 묶음을 UTF-8로 풀고,
        // 안 되면 ASCII 바이트만 푼다(%73%6B%2D, %EF%BD%93=전각 s).
        if c == '%' {
            if let Some((decoded, consumed)) = decode_percent_run(&chars[i..]) {
                out.push_str(&decoded);
                i += consumed;
                continue;
            }
            // 구형 %uXXXX 표기.
            if i + 5 < chars.len()
                && chars[i + 1] == 'u'
                && chars[i + 2..i + 6].iter().all(|c| c.is_ascii_hexdigit())
            {
                let hex: String = chars[i + 2..i + 6].iter().collect();
                if let Some(ch) = u32::from_str_radix(&hex, 16).ok().and_then(char::from_u32) {
                    out.push(ch);
                    i += 6;
                    continue;
                }
            }
        }
        // HTML 엔티티: &#115; &#x73; &Tab; 등(세미콜론 생략형 포함).
        if c == '&' {
            if let Some((decoded, consumed)) = decode_entity(&chars[i..]) {
                out.push(decoded);
                i += consumed;
                continue;
            }
        }
        // 유니코드 이스케이프 리터럴: \u0073 \u{73} \x73.
        if c == '\\' {
            if let Some((decoded, consumed)) = decode_escape(&chars[i..]) {
                out.push(decoded);
                i += consumed;
                continue;
            }
        }
        if is_combining_mark(c) || is_format_char(c) {
            i += 1;
            continue;
        }
        out.push(map_lookalike(c));
        i += 1;
    }
    out
}

fn decode_percent_run(chars: &[char]) -> Option<(String, usize)> {
    let mut bytes: Vec<u8> = Vec::new();
    let mut consumed = 0usize;
    while consumed + 2 < chars.len()
        && chars[consumed] == '%'
        && chars[consumed + 1].is_ascii_hexdigit()
        && chars[consumed + 2].is_ascii_hexdigit()
    {
        let hex: String = chars[consumed + 1..consumed + 3].iter().collect();
        bytes.push(u8::from_str_radix(&hex, 16).ok()?);
        consumed += 3;
    }
    if bytes.is_empty() {
        return None;
    }
    if let Ok(text) = std::str::from_utf8(&bytes) {
        // 제어문자로 풀리는 묶음은 건드리지 않는다(탭·줄바꿈 제외).
        if text
            .chars()
            .all(|c| !c.is_control() || matches!(c, '\t' | '\n' | '\r'))
        {
            return Some((text.to_string(), consumed));
        }
        return None;
    }
    // UTF-8이 아니면 ASCII 인쇄 가능 바이트만 풀고 나머지는 원문 유지.
    let mut out = String::new();
    let mut used = 0usize;
    for (idx, byte) in bytes.iter().enumerate() {
        if (0x20..=0x7e).contains(byte) || matches!(byte, b'\t' | b'\n' | b'\r') {
            out.push(*byte as char);
            used = (idx + 1) * 3;
        } else {
            break;
        }
    }
    (used > 0).then_some((out, used))
}

fn decode_entity(chars: &[char]) -> Option<(char, usize)> {
    // 숫자 엔티티 &#115; / &#x73; (세미콜론 선택).
    if chars.len() > 2 && chars[1] == '#' {
        let (radix, start) = if matches!(chars[2], 'x' | 'X') {
            (16, 3)
        } else {
            (10, 2)
        };
        let mut end = start;
        while end < chars.len() && chars[end].is_digit(radix) && end - start < 8 {
            end += 1;
        }
        if end > start {
            let digits: String = chars[start..end].iter().collect();
            let value = u32::from_str_radix(&digits, radix).ok()?;
            let ch = char::from_u32(value)?;
            if ch.is_control() && !matches!(ch, '\t' | '\n' | '\r') {
                return None;
            }
            let consumed = if end < chars.len() && chars[end] == ';' {
                end + 1
            } else {
                end
            };
            return Some((ch, consumed));
        }
        return None;
    }
    // 이름 엔티티 중 비밀 표기에 쓰일 수 있는 것만.
    const NAMED: &[(&str, char)] = &[
        ("amp", '&'),
        ("lt", '<'),
        ("gt", '>'),
        ("quot", '"'),
        ("apos", '\''),
        ("Tab", '\t'),
        ("NewLine", '\n'),
        ("colon", ':'),
        ("equals", '='),
        ("sol", '/'),
        ("bsol", '\\'),
        ("hyphen", '-'),
        ("dash", '-'),
        ("lowbar", '_'),
        ("period", '.'),
        ("semi", ';'),
        ("commat", '@'),
        ("dollar", '$'),
        ("percnt", '%'),
        ("plus", '+'),
        ("ast", '*'),
        ("excl", '!'),
        ("quest", '?'),
        ("num", '#'),
        ("lpar", '('),
        ("rpar", ')'),
        ("lsqb", '['),
        ("rsqb", ']'),
        ("lcub", '{'),
        ("rcub", '}'),
        ("verbar", '|'),
        ("grave", '`'),
        ("Hat", '^'),
        ("tilde", '~'),
        ("nbsp", ' '),
        ("ensp", ' '),
        ("emsp", ' '),
        ("thinsp", ' '),
    ];
    for (name, ch) in NAMED {
        let name_chars: Vec<char> = name.chars().collect();
        if chars.len() > name_chars.len()
            && chars[1..=name_chars.len()] == name_chars[..]
            && chars[name_chars.len() + 1] == ';'
        {
            return Some((*ch, name_chars.len() + 2));
        }
    }
    None
}

fn decode_escape(chars: &[char]) -> Option<(char, usize)> {
    if chars.len() < 3 {
        return None;
    }
    let (digits, consumed): (String, usize) = match chars[1] {
        'u' if chars[2] == '{' => {
            let mut end = 3;
            while end < chars.len() && chars[end].is_ascii_hexdigit() && end - 3 < 6 {
                end += 1;
            }
            if end == 3 || end >= chars.len() || chars[end] != '}' {
                return None;
            }
            (chars[3..end].iter().collect(), end + 1)
        }
        'u' => {
            if chars.len() < 6 || !chars[2..6].iter().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            (chars[2..6].iter().collect(), 6)
        }
        'U' => {
            if chars.len() < 10 || !chars[2..10].iter().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            (chars[2..10].iter().collect(), 10)
        }
        'x' => {
            if chars.len() < 4 || !chars[2..4].iter().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            (chars[2..4].iter().collect(), 4)
        }
        _ => return None,
    };
    let ch = u32::from_str_radix(&digits, 16)
        .ok()
        .and_then(char::from_u32)?;
    if ch.is_control() && !matches!(ch, '\t' | '\n' | '\r') {
        return None;
    }
    Some((ch, consumed))
}

/// 결합 문자·변이 선택자: s\u{301}k-처럼 토큰을 쪼개는 데 쓰인다.
pub(crate) fn is_combining_mark(c: char) -> bool {
    matches!(
        c,
        '\u{0300}'..='\u{036f}'
            | '\u{1ab0}'..='\u{1aff}'
            | '\u{1dc0}'..='\u{1dff}'
            | '\u{20d0}'..='\u{20ff}'
            | '\u{fe00}'..='\u{fe0f}'
            | '\u{fe20}'..='\u{fe2f}'
            | '\u{e0100}'..='\u{e01ef}'
    )
}

/// 전각·수학 영숫자·원문자·동형이의 문자·대시/점 변형을 ASCII로.
fn map_lookalike(c: char) -> char {
    match c {
        '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
        '\u{3000}' | '\u{00a0}' | '\u{2000}'..='\u{200a}' | '\u{202f}' | '\u{205f}' => ' ',
        // 수학 영숫자 블록(굵게·기울임·산세리프·고정폭 등 연속 구간).
        '\u{1d400}'..='\u{1d419}' => (b'A' + (c as u32 - 0x1d400) as u8) as char,
        '\u{1d41a}'..='\u{1d433}' => (b'a' + (c as u32 - 0x1d41a) as u8) as char,
        '\u{1d434}'..='\u{1d44d}' => (b'A' + (c as u32 - 0x1d434) as u8) as char,
        '\u{1d44e}'..='\u{1d467}' => (b'a' + (c as u32 - 0x1d44e) as u8) as char,
        '\u{1d468}'..='\u{1d481}' => (b'A' + (c as u32 - 0x1d468) as u8) as char,
        '\u{1d482}'..='\u{1d49b}' => (b'a' + (c as u32 - 0x1d482) as u8) as char,
        '\u{1d5a0}'..='\u{1d5b9}' => (b'A' + (c as u32 - 0x1d5a0) as u8) as char,
        '\u{1d5ba}'..='\u{1d5d3}' => (b'a' + (c as u32 - 0x1d5ba) as u8) as char,
        '\u{1d5d4}'..='\u{1d5ed}' => (b'A' + (c as u32 - 0x1d5d4) as u8) as char,
        '\u{1d5ee}'..='\u{1d607}' => (b'a' + (c as u32 - 0x1d5ee) as u8) as char,
        '\u{1d608}'..='\u{1d621}' => (b'A' + (c as u32 - 0x1d608) as u8) as char,
        '\u{1d622}'..='\u{1d63b}' => (b'a' + (c as u32 - 0x1d622) as u8) as char,
        '\u{1d63c}'..='\u{1d655}' => (b'A' + (c as u32 - 0x1d63c) as u8) as char,
        '\u{1d656}'..='\u{1d66f}' => (b'a' + (c as u32 - 0x1d656) as u8) as char,
        '\u{1d670}'..='\u{1d689}' => (b'A' + (c as u32 - 0x1d670) as u8) as char,
        '\u{1d68a}'..='\u{1d6a3}' => (b'a' + (c as u32 - 0x1d68a) as u8) as char,
        '\u{1d7ce}'..='\u{1d7ff}' => (b'0' + ((c as u32 - 0x1d7ce) % 10) as u8) as char,
        // 원문자·괄호 문자.
        '\u{24b6}'..='\u{24cf}' => (b'A' + (c as u32 - 0x24b6) as u8) as char,
        '\u{24d0}'..='\u{24e9}' => (b'a' + (c as u32 - 0x24d0) as u8) as char,
        '\u{2460}'..='\u{2468}' => (b'1' + (c as u32 - 0x2460) as u8) as char,
        // 키릴·그리스 동형이의 문자.
        '\u{0430}' | '\u{03b1}' => 'a',
        '\u{0435}' => 'e',
        '\u{043e}' | '\u{03bf}' => 'o',
        '\u{0440}' | '\u{03c1}' => 'p',
        '\u{0441}' => 'c',
        '\u{0445}' => 'x',
        '\u{043a}' => 'k',
        '\u{0443}' => 'y',
        '\u{0456}' | '\u{03b9}' => 'i',
        '\u{0458}' => 'j',
        '\u{0455}' => 's',
        '\u{04bb}' => 'h',
        '\u{03ba}' => 'k',
        '\u{03bd}' => 'v',
        '\u{03c4}' => 't',
        '\u{0410}' | '\u{0391}' => 'A',
        '\u{0412}' | '\u{0392}' => 'B',
        '\u{0415}' | '\u{0395}' => 'E',
        '\u{041a}' | '\u{039a}' => 'K',
        '\u{041c}' | '\u{039c}' => 'M',
        '\u{041d}' | '\u{0397}' => 'H',
        '\u{041e}' | '\u{039f}' => 'O',
        '\u{0420}' | '\u{03a1}' => 'P',
        '\u{0421}' => 'C',
        '\u{0422}' | '\u{03a4}' => 'T',
        '\u{0425}' | '\u{03a7}' => 'X',
        '\u{0406}' | '\u{0399}' => 'I',
        '\u{0405}' => 'S',
        '\u{0396}' => 'Z',
        '\u{039d}' => 'N',
        // 수학 script·fraktur·double-struck(EV2 결함2). 빈 자리
        // (미할당 코드포인트)는 아래 문자 상수 문자로 대체돼 있다.
        '\u{1d49c}'..='\u{1d4b5}' => (b'A' + (c as u32 - 0x1d49c) as u8) as char,
        '\u{1d4b6}'..='\u{1d4cf}' => (b'a' + (c as u32 - 0x1d4b6) as u8) as char,
        '\u{1d4d0}'..='\u{1d4e9}' => (b'A' + (c as u32 - 0x1d4d0) as u8) as char,
        '\u{1d4ea}'..='\u{1d503}' => (b'a' + (c as u32 - 0x1d4ea) as u8) as char,
        '\u{1d504}'..='\u{1d51c}' => (b'A' + (c as u32 - 0x1d504) as u8) as char,
        '\u{1d51e}'..='\u{1d537}' => (b'a' + (c as u32 - 0x1d51e) as u8) as char,
        '\u{1d538}'..='\u{1d551}' => (b'A' + (c as u32 - 0x1d538) as u8) as char,
        '\u{1d552}'..='\u{1d56b}' => (b'a' + (c as u32 - 0x1d552) as u8) as char,
        '\u{1d56c}'..='\u{1d585}' => (b'A' + (c as u32 - 0x1d56c) as u8) as char,
        '\u{1d586}'..='\u{1d59f}' => (b'a' + (c as u32 - 0x1d586) as u8) as char,
        '\u{212c}' => 'B',
        '\u{2130}' => 'E',
        '\u{2131}' => 'F',
        '\u{210b}' => 'H',
        '\u{2110}' => 'I',
        '\u{2112}' => 'L',
        '\u{2133}' => 'M',
        '\u{211b}' => 'R',
        '\u{212f}' => 'e',
        '\u{210a}' => 'g',
        '\u{2134}' => 'o',
        '\u{212d}' => 'C',
        '\u{210c}' => 'H',
        '\u{2111}' => 'I',
        '\u{211c}' => 'R',
        '\u{2128}' => 'Z',
        '\u{2102}' => 'C',
        '\u{210d}' => 'H',
        '\u{2115}' => 'N',
        '\u{2119}' => 'P',
        '\u{211a}' => 'Q',
        '\u{211d}' => 'R',
        '\u{2124}' => 'Z',
        '\u{210e}' => 'h',
        // 괄호 문자·원문자 0(EV2 결함2).
        '\u{249c}'..='\u{24b5}' => (b'a' + (c as u32 - 0x249c) as u8) as char,
        '\u{2474}'..='\u{247c}' => (b'1' + (c as u32 - 0x2474) as u8) as char,
        '\u{2488}'..='\u{2490}' => (b'1' + (c as u32 - 0x2488) as u8) as char,
        '\u{24ea}' | '\u{24ff}' => '0',
        // small-cap(EV2 결함2).
        '\u{1d00}' => 'a',
        '\u{0299}' => 'b',
        '\u{1d04}' => 'c',
        '\u{1d05}' => 'd',
        '\u{1d07}' => 'e',
        '\u{a730}' => 'f',
        '\u{0262}' => 'g',
        '\u{029c}' => 'h',
        '\u{026a}' => 'i',
        '\u{1d0a}' => 'j',
        '\u{1d0b}' => 'k',
        '\u{029f}' => 'l',
        '\u{1d0d}' => 'm',
        '\u{0274}' => 'n',
        '\u{1d0f}' => 'o',
        '\u{1d18}' => 'p',
        '\u{a7af}' => 'q',
        '\u{0280}' => 'r',
        '\u{a731}' => 's',
        '\u{1d1b}' => 't',
        '\u{1d1c}' => 'u',
        '\u{1d20}' => 'v',
        '\u{1d21}' => 'w',
        '\u{028f}' => 'y',
        '\u{1d22}' => 'z',
        // 아랍-인도 숫자(EV2 결함2: 전화번호 표기 변형).
        '\u{0660}'..='\u{0669}' => (b'0' + (c as u32 - 0x0660) as u8) as char,
        '\u{06f0}'..='\u{06f9}' => (b'0' + (c as u32 - 0x06f0) as u8) as char,
        // 대시·점·구분자 변형.
        '\u{2010}'..='\u{2015}' | '\u{2212}' | '\u{fe58}' | '\u{fe63}' => '-',
        '\u{2024}' | '\u{3002}' | '\u{00b7}' | '\u{30fb}' | '\u{2027}' | '\u{fe52}' => '.',
        '\u{2044}' | '\u{2215}' => '/',
        '\u{a789}' | '\u{2236}' | '\u{fe55}' | '\u{02f8}' | '\u{205a}' | '\u{16ec}' => ':',
        '\u{a78a}' | '\u{fe66}' => '=',
        '\u{fe6b}' => '@',
        '\u{2017}' => '_',
        _ => c,
    }
}

/// 스킴 없는 쿼리 문자열(`?key=...`, `&access_token=...`)의 비밀 값을
/// 지운다(BD2). URL 전체가 아니라 경로·쿼리만 에코되는 오류에서
/// `?key=` 값이 그대로 새던 구멍을 막는다.
fn redact_query_params(text: &str) -> String {
    const PARAMS: &[&str] = &[
        "key",
        "api_key",
        "api-key",
        "apikey",
        "api_token",
        "api-token",
        "apitoken",
        "x-api-key",
        "x_api_key",
        "access_token",
        "accesstoken",
        "refresh_token",
        "refreshtoken",
        "auth_token",
        "auth-token",
        "authtoken",
        "id_token",
        "session_token",
        "token",
        "secret",
        "client_secret",
        "client-secret",
        "password",
        "passwd",
        "auth",
        "authorization",
        "bearer",
        "private_key",
        "session",
        "session_id",
        "account_id",
        "org_id",
        "project_id",
        "user_id",
        "client_id",
    ];
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < text.len() {
        let ch = text[i..].chars().next().unwrap();
        // 프래그먼트(#access_token=...)도 같은 비밀 통로다(DH2).
        if ch == '?' || ch == '&' || ch == ';' || ch == '#' {
            let rest = &lower[i + 1..];
            // 구분자 변형: =, :, 인코딩된 %3D, 양쪽 공백(DH2).
            let sep_len = |after: &str| -> Option<usize> {
                let trimmed = after.trim_start_matches([' ', '\t']);
                let skipped = after.len() - trimmed.len();
                if trimmed.starts_with('=') || trimmed.starts_with(':') {
                    Some(skipped + 1)
                } else if trimmed.starts_with("%3d") {
                    Some(skipped + 3)
                } else {
                    None
                }
            };
            if let Some((param, sep)) = PARAMS
                .iter()
                .filter_map(|p| {
                    rest.starts_with(*p)
                        .then(|| sep_len(&rest[p.len()..]).map(|s| (*p, s)))
                        .flatten()
                })
                .max_by_key(|(p, _)| p.len())
            {
                let mut value_start = i + 1 + param.len() + sep;
                while value_start < text.len()
                    && matches!(text.as_bytes()[value_start], b' ' | b'\t')
                {
                    value_start += 1;
                }
                let mut j = value_start;
                while j < text.len() {
                    let c = text[j..].chars().next().unwrap();
                    if c.is_whitespace()
                        || matches!(c, '&' | ';' | '#' | '"' | '\'' | ',' | ')' | ']' | '}')
                    {
                        break;
                    }
                    j += c.len_utf8();
                }
                if j > value_start {
                    out.push_str(&text[i..value_start]);
                    out.push_str("[제거]");
                    i = j;
                    continue;
                }
            }
        }
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// URL의 사용자정보(user:pass@)·쿼리·프래그먼트를 지운다.
/// 스킴 변형(ws/wss/ftp 등 임의 스킴, 대소문자, 역슬래시 구분자
/// `https:\\`, 스킴 없는 프로토콜 상대 `//user:pass@host`)도
/// 같은 URL로 본다(DH2 결함4: http/https만 보면 우회된다).
fn redact_urls(text: &str) -> String {
    // URL 시작 위치와 스킴 길이(구분자 포함)를 찾는다.
    fn find_url(rest: &str) -> Option<(usize, usize)> {
        let bytes = rest.as_bytes();
        let mut i = 0usize;
        while i + 1 < bytes.len() {
            // 스킴:// 또는 스킴:\\ / 스킴:/\ 혼합 구분자
            if bytes[i] == b':'
                && matches!(bytes[i + 1], b'/' | b'\\')
                && i + 2 < bytes.len()
                && matches!(bytes[i + 2], b'/' | b'\\')
            {
                // 콜론 앞이 스킴 문법([a-z][a-z0-9+.-]*)인지 확인한다.
                let mut start = i;
                while start > 0
                    && (bytes[start - 1].is_ascii_alphanumeric()
                        || matches!(bytes[start - 1], b'+' | b'-' | b'.'))
                {
                    start -= 1;
                }
                if start < i && bytes[start].is_ascii_alphabetic() {
                    return Some((start, i + 3 - start));
                }
            }
            // 프로토콜 상대 //authority: 앞이 경계이고 authority에
            // '@'나 '.'이 있을 때만 URL로 본다(나눗셈·주석 오인 방지).
            if bytes[i] == b'/'
                && bytes[i + 1] == b'/'
                && (i == 0
                    || matches!(
                        bytes[i - 1],
                        b' ' | b'\t' | b'\n' | b'\r' | b'"' | b'\'' | b'(' | b'<' | b'='
                    ))
            {
                let authority: &str = rest[i + 2..]
                    .split(|c: char| {
                        c.is_whitespace() || matches!(c, '/' | '?' | '#' | '"' | '\'' | ')' | '>')
                    })
                    .next()
                    .unwrap_or("");
                if authority.contains('@') || authority.contains('.') {
                    return Some((i, 2));
                }
            }
            i += 1;
        }
        None
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    loop {
        let Some((start, scheme_len)) = find_url(rest) else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..start]);
        let url = &rest[start..];
        let end = url
            .find(|c: char| {
                c.is_whitespace() || matches!(c, '"' | '\'' | ')' | ']' | '>' | '}' | ',')
            })
            .unwrap_or(url.len());
        let (url, tail) = url.split_at(end);
        let after_scheme = &url[scheme_len..];
        // 사용자정보 제거: scheme://user:pass@host -> scheme://host
        let authority_end = after_scheme.find('/').unwrap_or(after_scheme.len());
        let authority = &after_scheme[..authority_end];
        let host_part = match authority.rfind('@') {
            Some(at) => &after_scheme[at + 1..],
            None => after_scheme,
        };
        let clean_end = host_part.find(['?', '#']).unwrap_or(host_part.len());
        out.push_str(&url[..scheme_len]);
        out.push_str(&host_part[..clean_end]);
        if clean_end < host_part.len() {
            out.push_str("[쿼리 제거]");
        }
        rest = tail;
    }
    out
}

/// `라벨[:=]값` 형태의 비밀·계정 식별자 값을 지운다(Bearer 포함).
fn redact_labeled_values(text: &str) -> String {
    const LABELS: &[&str] = &[
        "proxy-authorization",
        "authorization",
        "x-api-key",
        "x_api_key",
        "x-goog-api-key",
        "x-auth-token",
        "x-access-token",
        "x-csrf-token",
        "x-session-token",
        "api_key",
        "api-key",
        "api key",
        "api.key",
        "apikey",
        "api_token",
        "api-token",
        "apitoken",
        "api_secret",
        "access_token",
        "access-token",
        "accesstoken",
        "refresh_token",
        "refresh-token",
        "refreshtoken",
        "auth_token",
        "auth-token",
        "authtoken",
        "id_token",
        "id-token",
        "session_token",
        "csrf_token",
        "bearer_token",
        "bearer-token",
        "client_secret",
        "client-secret",
        "clientsecret",
        "client_id",
        "client-id",
        "clientid",
        "secret_key",
        "secret-key",
        "secret key",
        "secretkey",
        "access_key",
        "access-key",
        "access key",
        "aws_access_key_id",
        "aws_secret_access_key",
        "private_key",
        "private-key",
        "private key",
        "privatekey",
        "signing_key",
        "signing-key",
        "webhook_secret",
        "webhook-secret",
        "app_secret",
        "consumer_secret",
        "encryption_key",
        "service_account_key",
        "credential",
        "credentials",
        "cookie",
        "set-cookie",
        "session_id",
        "sessionid",
        "session",
        "secret",
        "password",
        "passwd",
        "token",
        "auth",
        "key",
        "account_id",
        "account-id",
        "account id",
        "accountid",
        "org_id",
        "orgid",
        "organization_id",
        "project_id",
        "projectid",
        "workspace_id",
        "workspaceid",
        "user_id",
        "userid",
        "customer_id",
        "customerid",
        "bearer",
        "basic",
        "digest",
        "negotiate",
    ];
    let lower = text.to_ascii_lowercase();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < text.len() {
        // 라벨 시작 위치에서 가장 긴 라벨을 찾는다. 앞 글자가
        // 영숫자면 다른 단어의 일부(monkey의 key)라 제외하지만,
        // `_`·`-`·`.` 뒤(my_token, x.api_key)는 라벨로 본다(DH2).
        let matched = LABELS
            .iter()
            .filter(|label| {
                lower[i..].starts_with(**label)
                    && (i == 0
                        || !text[..i]
                            .chars()
                            .next_back()
                            .is_some_and(|c| c.is_ascii_alphanumeric()))
            })
            .max_by_key(|label| label.len());
        let Some(label) = matched else {
            let ch = text[i..].chars().next().unwrap();
            out.push(ch);
            i += ch.len_utf8();
            continue;
        };
        let mut j = i + label.len();
        // 라벨 뒤 구분자를 건너뛰고 값을 찾는다(DH2 구분자 변형:
        // :=, =>, ->, |, >, 전각 ：＝, 인코딩 %3D·&#61;, 줄바꿈,
        // 여는 괄호·백틱). 강한 구분자가 있어야 값으로 본다.
        let mut saw_sep = false;
        let mut quote: Option<char> = None;
        loop {
            let rest = &text[j..];
            let lower_rest = &lower[j..];
            if rest.starts_with("%3d") || lower_rest.starts_with("%3d") {
                saw_sep = true;
                j += 3;
            } else if rest.starts_with("&#61;") {
                saw_sep = true;
                j += 5;
            } else if lower_rest.starts_with("&#x3d;") {
                saw_sep = true;
                j += 6;
            } else if rest.starts_with("=>") || rest.starts_with("->") || rest.starts_with(":=") {
                saw_sep = true;
                j += 2;
            } else if let Some(ch) = rest.chars().next() {
                if matches!(ch, ':' | '=' | '|' | '>' | '：' | '＝') {
                    saw_sep = true;
                    j += ch.len_utf8();
                } else if ch.is_whitespace() || matches!(ch, '(' | '[' | '{' | '<') {
                    j += ch.len_utf8();
                } else if matches!(ch, '"' | '\'' | '`') {
                    quote = Some(ch);
                    j += ch.len_utf8();
                } else {
                    break;
                }
            } else {
                break;
            }
        }
        // bearer·basic·digest·negotiate는 공백만으로 값이 이어진다.
        // 그 외 라벨은 강한 구분자가 있어야 값으로 본다("token
        // 사용량" 같은 일반 문구를 지우지 않기 위해). 따옴표로 감싼
        // 값은 공백을 포함해 닫는 따옴표까지가 값이고, 쿠키는
        // 공백을 포함해 `;`·줄바꿈까지가 값이다.
        let value_start = j;
        let is_cookie = matches!(*label, "cookie" | "set-cookie");
        while j < text.len() {
            let ch = text[j..].chars().next().unwrap();
            if let Some(q) = quote {
                if ch == q || ch == '\n' {
                    break;
                }
            } else if is_cookie {
                if matches!(ch, ';' | '\n' | '\r' | '"' | '\'') {
                    break;
                }
            } else if ch.is_whitespace() || matches!(ch, '"' | '\'' | ',' | ';' | ')' | ']' | '}') {
                break;
            }
            j += ch.len_utf8();
        }
        if (matches!(*label, "bearer" | "basic" | "digest" | "negotiate") || saw_sep)
            && j > value_start
        {
            // "Authorization: Bearer <토큰>"은 스킴 뒤 토큰까지 지운다.
            // token·apikey·hmac 등 다른 인증 스킴도 같다(DH2).
            let scheme = text[value_start..j].to_ascii_lowercase();
            if matches!(
                scheme.as_str(),
                "bearer"
                    | "basic"
                    | "token"
                    | "digest"
                    | "negotiate"
                    | "hmac"
                    | "apikey"
                    | "api-key"
                    | "api_key"
            ) {
                let mut k = j;
                while k < text.len() && matches!(text.as_bytes()[k], b' ' | b'\t') {
                    k += 1;
                }
                let token_start = k;
                while k < text.len() {
                    let ch = text[k..].chars().next().unwrap();
                    if ch.is_whitespace() || matches!(ch, '"' | '\'' | ',' | ';' | ')' | ']' | '}')
                    {
                        break;
                    }
                    k += ch.len_utf8();
                }
                if k > token_start {
                    j = k;
                }
            }
            out.push_str(&text[i..value_start]);
            out.push_str("[제거]");
            i = j;
        } else {
            out.push_str(&text[i..i + label.len()]);
            i += label.len();
        }
    }
    out
}

/// 이메일 주소를 지운다.
fn redact_emails(text: &str) -> String {
    let is_local = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-');
    let is_domain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-');
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('@') {
        let (before, after_at) = rest.split_at(at);
        let local_start = before
            .char_indices()
            .rev()
            .take_while(|(_, c)| is_local(*c))
            .last()
            .map(|(i, _)| i)
            .unwrap_or(before.len());
        let domain = &after_at[1..];
        let domain_end = domain
            .char_indices()
            .take_while(|(_, c)| is_domain(*c))
            .last()
            .map(|(i, c)| i + c.len_utf8())
            .unwrap_or(0);
        let domain_text = &domain[..domain_end];
        let valid = local_start < before.len()
            && domain_text.contains('.')
            && !domain_text.starts_with('.')
            && !domain_text.ends_with('.');
        if valid {
            out.push_str(&before[..local_start]);
            out.push_str("[이메일 제거]");
            rest = &domain[domain_end..];
        } else {
            out.push_str(&rest[..at + 1]);
            rest = &rest[at + 1..];
        }
    }
    out.push_str(rest);
    out
}

/// 토큰 문자 범위. 키 안에 끼는 구분자(: | % # @ \\)에서 토큰이
/// 쪼개져 패턴을 피하지 않게 범위 안에 넣는다(DH2 토큰 범위 변형).
fn is_token_char(c: char) -> bool {
    // 키 안에 끼는 구분자(: | % # @ \)에서 토큰이 쪼개져
    // 패턴을 피하지 않게 범위 안에 넣는다(DH2 토큰 범위 변형).
    c.is_ascii_alphanumeric()
        || matches!(
            c,
            '-' | '_' | '.' | '/' | '+' | '*' | '=' | '~' | ':' | '|' | '%' | '#' | '@' | '\\'
        )
}
fn looks_secret(token: &str) -> bool {
    let t = token.trim_matches(|c| {
        matches!(
            c,
            '.' | '/' | '+' | '=' | '~' | ':' | '|' | '%' | '#' | '@' | '\\'
        )
    });
    if t.len() < 8 {
        return false;
    }
    const PREFIXES: &[&str] = &[
        "sk-",
        "sk_",
        "gsk_",
        "AIza",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "xoxa-",
        "xoxr-",
        "xoxs-",
        "hf_",
        "xai-",
        "pplx-",
        "nvapi-",
        "glpat-",
        "gldt-",
        "AKIA",
        "ASIA",
        "ABIA",
        "ACCA",
        "r8_",
        "ya29.",
        "GOCSPX-",
        "1//0",
        "rk_live_",
        "rk_test_",
        "whsec_",
        "xapp-",
        "xoxe-",
        "npm_",
        "pypi-",
        "dop_v1_",
        "shpat_",
        "shpca_",
        "shppa_",
        "shpss_",
        "sq0atp-",
        "sq0csp-",
        "SG.",
    ];
    // 접두사 대소문자 변형(SK-, Ghp_ 등)도 같은 키로 본다(BD2).
    // 토큰 중간에 구분자 뒤로 붙은 접두사((sk-..., :sk-...)도
    // 보되, 단어 속 부분 문자열(task-force의 sk-)은 제외한다(DH2).
    let t_lower = t.to_ascii_lowercase();
    for prefix in PREFIXES {
        let p = prefix.to_ascii_lowercase();
        let mut from = 0usize;
        while let Some(rel) = t_lower[from..].find(&p) {
            let at = from + rel;
            let boundary = at == 0
                || !t_lower[..at]
                    .chars()
                    .next_back()
                    .is_some_and(|c| c.is_ascii_alphanumeric());
            let suffix_alnum = t[at + p.len()..]
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .count();
            if boundary && suffix_alnum >= 4 {
                return true;
            }
            from = at + p.len();
        }
    }
    // 부분 마스킹 키: sk-...abcd / ****1234 / abcd...wxyz
    if (t.contains("...") || t.contains("***"))
        && t.chars().filter(|c| c.is_ascii_alphanumeric()).count() >= 4
    {
        return true;
    }
    // JWT: eyJ로 시작하는 점 2개 이상 토큰
    if t.starts_with("eyJ") && t.matches('.').count() >= 2 {
        return true;
    }
    // UUID
    let parts: Vec<&str> = t.split('-').collect();
    if parts.len() == 5
        && parts.iter().map(|p| p.len()).collect::<Vec<_>>() == vec![8, 4, 4, 4, 12]
        && parts
            .iter()
            .all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
    {
        return true;
    }
    // 긴 16진수(계정ID·해시형 키). 숫자만인 긴 수는 전화·주문번호일
    // 수 있어 문자(a-f)가 섞인 경우만 지운다.
    if t.len() >= 32
        && t.chars().all(|c| c.is_ascii_hexdigit())
        && t.chars().any(|c| c.is_ascii_alphabetic())
    {
        return true;
    }
    // 구분자(-·_·.)로 한 글자씩 쪼갠 접두사 키(EK2):
    // s.k.a.b.c…, s-k-a-b-c…처럼 조각이 많고 결합본이 알려진
    // 접두사로 시작하면 키로 본다. 모델명(gpt-oss-120b 등)은
    // 조각 수·접두사가 달라 걸리지 않는다.
    let segments: Vec<&str> = t
        .split(['-', '_', '.'])
        .filter(|seg| !seg.is_empty())
        .collect();
    if segments.len() >= 3 {
        let joined: String = segments.concat().to_ascii_lowercase();
        const CORES: &[&str] = &[
            "sk",
            "gsk",
            "aiza",
            "ghp",
            "gho",
            "ghu",
            "ghs",
            "ghr",
            "githubpat",
            "xoxb",
            "xoxp",
            "hf",
            "xai",
            "pplx",
            "nvapi",
            "glpat",
            "akia",
            "ya29",
            "gocspx",
        ];
        // 접두사 자체가 조각나 있어야 한다(s.k.… / g.h.p.…).
        // hf.co 같은 도메인은 접두사가 한 조각이라 걸리지 않는다.
        let split_core = CORES.iter().any(|core| {
            let mut acc = String::new();
            let mut pieces = 0usize;
            for seg in &segments {
                if acc.len() >= core.len() {
                    break;
                }
                acc.push_str(&seg.to_ascii_lowercase());
                pieces += 1;
            }
            pieces >= 2 && acc == *core
        });
        if joined.len() >= 12 && split_core && CORES.iter().any(|core| joined.starts_with(core)) {
            return true;
        }
    }
    // 점으로 나눈 긴 16진수(EK2): 점을 빼면 32자 이상 16진수다.
    if t.contains('.') {
        let undotted: String = t.chars().filter(|c| *c != '.').collect();
        if undotted.len() >= 32
            && undotted.chars().all(|c| c.is_ascii_hexdigit())
            && undotted.chars().any(|c| c.is_ascii_alphabetic())
        {
            return true;
        }
    }
    // 접두사 없는 긴 base64형 토큰(40자 이상, 대소문자·숫자
    // 혼합)은 키로 본다(DH2). 점이 섞인 긴 토큰도 같다(EK2:
    // AbCd.1234.EfGh… 형태가 점 때문에 빠져나가던 틈). 모델명·
    // 경로처럼 소문자와 구분자만으로 된 토큰은 건드리지 않는다.
    t.len() >= 40
        && t.chars().filter(|c| c.is_ascii_alphanumeric()).count() >= 36
        && t.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '=' | '.'))
        && t.chars().any(|c| c.is_ascii_lowercase())
        && t.chars().any(|c| c.is_ascii_uppercase())
        && t.chars().any(|c| c.is_ascii_digit())
}
/// 공백·탭·줄바꿈으로 쪼갠 비밀 표기를 지운다(EK2): `s k - a b c…`,
/// `sk- abc def123`, `a p i _ k e y = 값`, 4자씩 띄운 긴 토큰 등.
/// 공백을 지운 결합본이 키 패턴·라벨 값·긴 혼합 토큰일 때만
/// 지우므로 일반 영어 문장은 건드리지 않는다.
fn redact_spaced_tokens(text: &str) -> String {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < chars.len() {
        if !is_token_char(chars[i].1) {
            out.push(chars[i].1);
            i += 1;
            continue;
        }
        // 토큰 문자 조각이 단일 공백류로 이어지는 최대 구간을 모은다.
        // (조각 시작 바이트, 조각) 목록으로 원문 구간을 복원한다.
        let mut chunks: Vec<(usize, String)> = Vec::new();
        let mut j = i;
        loop {
            let chunk_start = chars[j].0;
            let mut chunk = String::new();
            while j < chars.len() && is_token_char(chars[j].1) {
                chunk.push(chars[j].1);
                j += 1;
            }
            chunks.push((chunk_start, chunk));
            // 단일 공백류 뒤에 토큰 문자가 이어질 때만 확장한다.
            if j + 1 < chars.len()
                && matches!(chars[j].1, ' ' | '\t' | '\n')
                && is_token_char(chars[j + 1].1)
            {
                j += 1;
                continue;
            }
            break;
        }
        // 앞 단어("bad s k - …")가 붙어 있어도 비밀 구간만 지우도록
        // 조각 접미사를 모두 검사해 가장 이른 비밀 시작을 찾는다.
        let mut secret_from: Option<usize> = None;
        for start in 0..chunks.len().saturating_sub(1) {
            let suffix: Vec<String> = chunks[start..].iter().map(|(_, c)| c.clone()).collect();
            let joined: String = suffix.concat();
            if looks_secret(&joined)
                || spaced_label_value(&joined)
                || spaced_long_token(&suffix, &joined)
            {
                secret_from = Some(start);
                break;
            }
        }
        let start_byte = chars[i].0;
        let end_byte = if j < chars.len() {
            chars[j].0
        } else {
            text.len()
        };
        match secret_from {
            Some(start) => {
                out.push_str(&text[start_byte..chunks[start].0]);
                out.push_str("[키 제거]");
            }
            None => out.push_str(&text[start_byte..end_byte]),
        }
        i = j;
    }
    out
}

/// 결합본이 `라벨=값`/`라벨:값`/`bearer값` 형태인지(공백 분할 라벨).
fn spaced_label_value(joined: &str) -> bool {
    let lower = joined.to_ascii_lowercase();
    const LABELS: &[&str] = &[
        "api_key",
        "api-key",
        "apikey",
        "api_token",
        "access_token",
        "refresh_token",
        "auth_token",
        "client_secret",
        "secret_key",
        "private_key",
        "authorization",
        "password",
        "passwd",
        "secret",
        "token",
        "auth",
        "key",
        "bearer",
        "cookie",
        "session",
        "account_id",
        "client_id",
    ];
    for label in LABELS {
        if let Some(rest) = lower.strip_prefix(label) {
            let value = rest
                .strip_prefix(['=', ':', '|', '>'])
                .unwrap_or(if *label == "bearer" { rest } else { "" });
            if value.chars().filter(|c| c.is_ascii_alphanumeric()).count() >= 4 {
                return true;
            }
        }
    }
    false
}

/// 4자 안팎으로 띄운 접두사 없는 긴 혼합 토큰인지. 일반 문장과
/// 구분하기 위해 조각이 짧고 대·소문자·숫자가 섞인 경우만 본다.
fn spaced_long_token(chunks: &[String], joined: &str) -> bool {
    chunks.len() >= 3
        && chunks.iter().all(|c| c.chars().count() <= 8)
        && joined.len() >= 24
        && joined
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '+' | '/' | '=' | '.'))
        && joined.chars().any(|c| c.is_ascii_lowercase())
        && joined.chars().any(|c| c.is_ascii_uppercase())
        && joined.chars().any(|c| c.is_ascii_digit())
}

/// 토큰 단위로 키 패턴·부분 마스킹·JWT·긴 16진수·UUID를 지운다.
fn redact_tokens(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut token = String::new();
    let flush = |token: &mut String, out: &mut String| {
        if looks_secret(token) {
            out.push_str("[키 제거]");
        } else {
            out.push_str(token);
        }
        token.clear();
    };
    for ch in text.chars() {
        if is_token_char(ch) {
            token.push(ch);
        } else {
            flush(&mut token, &mut out);
            out.push(ch);
        }
    }
    flush(&mut token, &mut out);
    out
}

/// 서식 문자(유니코드 Cf): 양방향 제어·제로폭·태그 문자 등.
/// 오류 에코·스킬 제목 등에 섞이면 화면 표시를 위조할 수 있어 제거한다.
pub fn is_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00ad}'
            | '\u{0600}'..='\u{0605}'
            | '\u{061c}'
            | '\u{06dd}'
            | '\u{070f}'
            | '\u{0890}'..='\u{0891}'
            | '\u{08e2}'
            | '\u{180e}'
            | '\u{200b}'..='\u{200f}'
            | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{206f}'
            | '\u{feff}'
            | '\u{fff9}'..='\u{fffb}'
            | '\u{110bd}'
            | '\u{110cd}'
            | '\u{13430}'..='\u{1343f}'
            | '\u{1bca0}'..='\u{1bca3}'
            | '\u{1d173}'..='\u{1d182}'
            | '\u{e0001}'
            | '\u{e0020}'..='\u{e007f}'
    )
}

/// 제어문자를 공백으로 바꾸고 서식 문자(Cf)를 제거한 뒤 길이를
/// 상한으로 자른 표시용 메시지. err() 경유 메시지는 여기서 공통
/// redaction까지 거친다(AD2). 허용목록 실패 오류는 호출 쪽에서
/// 입력 원문을 넣지 않는 것이 원칙이고, 이 정제는 마지막 방어다.
fn sanitize_message(message: &str) -> String {
    // 마스킹 전 길이 상한(EU2 결함8): 표시 상한 500자의 8배까지만
    // 정규화·마스킹한다. 거대 원문을 전부 마스킹하면 오류 1건이
    // CPU·메모리를 소모할 수 있고, 경계 너머는 표시되지 않는다.
    let bounded: String = message.chars().take(MAX_ERROR_MESSAGE_CHARS * 8).collect();
    let redacted = redact_sensitive(&bounded, None);
    let message = redacted.as_str();
    let mut out = String::with_capacity(message.len().min(MAX_ERROR_MESSAGE_CHARS * 3));
    let mut count = 0usize;
    for ch in message.chars() {
        if count >= MAX_ERROR_MESSAGE_CHARS {
            out.push('…');
            break;
        }
        if is_format_char(ch) {
            continue;
        }
        out.push(if ch.is_control() { ' ' } else { ch });
        count += 1;
    }
    out
}

pub fn err(code: &str, message: impl std::fmt::Display) -> String {
    // 오타·콜론 포함 코드는 프론트 분기를 깨므로 INTERNAL로 강등한다.
    // 개발 빌드에서는 호출 지점을 바로 찾을 수 있게 단언으로 알린다.
    #[cfg(not(test))]
    debug_assert!(is_known_code(code), "미등록 IPC 오류 코드: {code}");
    let code = normalize_error_code(code);
    format!("{code}:{}", sanitize_message(&message.to_string()))
}

/// 조건부 확인 가능 COST_GUARD_BLOCKED 표식(BR2). 프론트 contract.ts
/// COST_CONFIRMABLE_MARKER·모의 mock.ts와 같은 문자열이어야 한다.
/// 표식이 없는 COST_GUARD_BLOCKED는 모델·주소 경성 차단이라 확인해도
/// 진행할 수 없으므로, 화면이 확인 창·확인 재시도를 내지 않는 기준이다.
/// 표식은 메시지 맨 앞에만 붙이고 화면 표시 전에 프론트가 떼어 낸다.
pub const COST_CONFIRMABLE_MARKER: &str = "[확인 가능] ";

/// 민감정보 확인 범위 표식(CY2 결함3). SENSITIVE_CONFIRM_REQUIRED 오류
/// 메시지 맨 앞에 붙어 확인 범위(현재문/이전 대화)를 구조화해 전달한다.
/// 프론트는 표시 문구 부분일치가 아니라 이 표식으로만 범위를 판정하고,
/// 표시 전에 떼어 낸다. 프론트 contract.ts
/// SENSITIVE_SCOPE_CURRENT_MARKER·SENSITIVE_SCOPE_CONTEXT_MARKER,
/// 모의 mock.ts와 같은 문자열이어야 한다. 표식이 없는
/// SENSITIVE_CONFIRM_REQUIRED는 범위를 알 수 없어 프론트가 확인 창을
/// 내지 않고 그대로 막는다(fail-closed).
pub const SENSITIVE_SCOPE_CURRENT_MARKER: &str = "[범위:현재문] ";
pub const SENSITIVE_SCOPE_CONTEXT_MARKER: &str = "[범위:이전대화] ";

/// 민감정보 확인 필요 차단. context=true면 이전 대화 맥락 범위,
/// false면 현재문(질문·첨부·스킬) 범위다.
pub fn sensitive_confirm_required(context: bool, message: impl std::fmt::Display) -> String {
    let marker = if context {
        SENSITIVE_SCOPE_CONTEXT_MARKER
    } else {
        SENSITIVE_SCOPE_CURRENT_MARKER
    };
    err("SENSITIVE_CONFIRM_REQUIRED", format!("{marker}{message}"))
}

/// 확인하면 진행 가능한 조건부 비용가드 차단(조건부 업체 confirm 없음 전용).
/// 경성 차단(허용목록·호스트·명시 차단)은 이 함수를 쓰지 않는다.
pub fn cost_confirmable(message: impl std::fmt::Display) -> String {
    err(
        "COST_GUARD_BLOCKED",
        format!("{COST_CONFIRMABLE_MARKER}{message}"),
    )
}

pub fn invalid(message: impl std::fmt::Display) -> String {
    err("INVALID_INPUT", message)
}

pub fn internal(message: impl std::fmt::Display) -> String {
    err("INTERNAL", message)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn error_codes_are_sorted_unique_and_well_formed() {
        let mut sorted = ERROR_CODES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.as_slice(), ERROR_CODES, "알파벳순·중복 없음");
        for code in ERROR_CODES {
            assert!(
                code.chars().all(|c| c.is_ascii_uppercase() || c == '_'),
                "코드 형식 위반: {code}"
            );
            assert!(is_known_code(code));
        }
        assert!(!is_known_code("MCP_NOT_VERIFIED"));
        assert_eq!(invalid("x"), "INVALID_INPUT:x");
        assert_eq!(internal("y"), "INTERNAL:y");
    }

    #[test]
    fn unknown_code_is_demoted_to_internal() {
        // 미등록 코드는 리터럴로 쓰면 검사 스크립트가 사용처로 오인하므로 조립한다.
        let typo = format!("QUOTA_{}", "EXCEED");
        assert_eq!(err(&typo, "한도"), "INTERNAL:한도");
        let colon = format!("{}:{}", "BAD", "CODE");
        assert_eq!(err(&colon, "x"), "INTERNAL:x");
        assert_eq!(err("", "x"), "INTERNAL:x");
        assert_eq!(err("QUOTA_EXCEEDED", "한도"), "QUOTA_EXCEEDED:한도");
        // 구조화 error_code 경로도 같은 강등 규칙을 쓴다(DI2).
        assert_eq!(normalize_error_code(&typo), "INTERNAL");
        assert_eq!(normalize_error_code(""), "INTERNAL");
        assert_eq!(normalize_error_code("QUOTA_EXCEEDED"), "QUOTA_EXCEEDED");
    }

    #[test]
    fn cost_confirmable_marker_distinguishes_conditional_block() {
        // BR2: 조건부 확인 가능 차단만 표식을 달고, 경성 차단은 달지 않는다.
        let confirmable = cost_confirmable("조건부 업체입니다.");
        assert_eq!(
            confirmable,
            "COST_GUARD_BLOCKED:[확인 가능] 조건부 업체입니다."
        );
        let hard = err("COST_GUARD_BLOCKED", "허용목록에 없습니다.");
        assert!(!hard.contains(COST_CONFIRMABLE_MARKER), "{hard}");
    }

    #[test]
    fn sensitive_scope_marker_distinguishes_current_and_context() {
        // CY2 결함3: 범위는 표시 문구가 아니라 구조화 표식으로 전달한다.
        let current = sensitive_confirm_required(
            false,
            "민감한 정보가 현재 질문·첨부·스킬에서 감지됐습니다.",
        );
        assert_eq!(
            current,
            "SENSITIVE_CONFIRM_REQUIRED:[범위:현재문] 민감한 정보가 현재 질문·첨부·스킬에서 감지됐습니다."
        );
        let context = sensitive_confirm_required(true, "민감한 정보가 이전 대화에서 감지됐습니다.");
        assert_eq!(
            context,
            "SENSITIVE_CONFIRM_REQUIRED:[범위:이전대화] 민감한 정보가 이전 대화에서 감지됐습니다."
        );
        assert!(
            !current.contains(SENSITIVE_SCOPE_CONTEXT_MARKER),
            "{current}"
        );
        assert!(
            !context.contains(SENSITIVE_SCOPE_CURRENT_MARKER),
            "{context}"
        );
    }

    #[test]
    fn message_control_chars_and_length_are_sanitized() {
        assert_eq!(internal("a\nb\rc\td\u{0}e"), "INTERNAL:a b c d e");
        let long = "가".repeat(MAX_ERROR_MESSAGE_CHARS + 100);
        let out = internal(&long);
        let msg = out.strip_prefix("INTERNAL:").unwrap();
        assert_eq!(msg.chars().count(), MAX_ERROR_MESSAGE_CHARS + 1);
        assert!(msg.ends_with('…'));
        // 상한 이하 메시지는 그대로 둔다.
        let exact = "나".repeat(MAX_ERROR_MESSAGE_CHARS);
        assert_eq!(internal(&exact), format!("INTERNAL:{exact}"));
    }

    #[test]
    fn message_format_chars_are_removed() {
        // 양방향 제어·제로폭·태그 문자는 오류 에코에서 제거한다(AU2).
        assert_eq!(
            invalid("모르는 업체입니다: a\u{202e}b\u{200b}c\u{2066}d\u{e0041}"),
            "INVALID_INPUT:모르는 업체입니다: abcd"
        );
        assert!(!redact_sensitive("x\u{202e}y", None).contains('\u{202e}'));
    }

    #[test]
    fn redaction_removes_keys_email_account_and_url_query() {
        // 현재 키 정확 일치가 아니어도 패턴·라벨로 지운다(AD2).
        let cases = [
            (
                concat!("bad key sk", "-otherprovider123456"),
                concat!("sk", "-otherprovider123456"),
            ),
            ("partial sk-...wxyz1234", "wxyz1234"),
            ("masked ****1234abcd", "1234abcd"),
            (concat!("AI", "zaSyD1234567890abcdefghij"), "AIzaSyD"),
            (
                concat!("Authorization: Bear", "er abcdef123456"),
                "abcdef123456",
            ),
            ("api_key=zzz999888777", "zzz999888777"),
            ("user@example.com 계정", "user@example.com"),
            (
                "account_id: 0123456789abcdef0123456789abcdef",
                "0123456789abcdef",
            ),
            ("org_id=org-987654321", "org-987654321"),
            (
                "see https://api.example.com/v1?key=secretvalue123&x=1 end",
                "secretvalue123",
            ),
            ("https://user:pass1234@api.example.com/v1", "pass1234"),
            (
                concat!(
                    "token ey",
                    "JhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.signaturepart"
                ),
                "eyJhbGciOiJIUzI1NiJ9",
            ),
        ];
        for (input, secret) in cases {
            let out = redact_sensitive(input, Some(concat!("sk", "-currentkey000000")));
            assert!(!out.contains(secret), "{input} -> {out}");
        }
        // 현재 키 정확 일치도 지운다.
        assert!(!redact_sensitive(
            concat!("k sk", "-currentkey000000"),
            Some(concat!("sk", "-currentkey000000"))
        )
        .contains(concat!("sk", "-currentkey000000")));
        // 일반 문구·모델명은 건드리지 않는다.
        let plain = "Groq 오류 429: openai/gpt-oss-120b 한도 초과, token 사용량을 확인하세요.";
        assert_eq!(redact_sensitive(plain, None), plain);
        // err() 경유 메시지도 redaction을 거친다.
        assert!(!internal("실패 user@example.com").contains("user@example.com"));
    }

    #[test]
    fn redaction_blocks_variant_bypasses() {
        // BD2 변형 우회: 서식문자 쪼개기, 스킴 대소문자, 스킴 없는
        // ?key=, 확장 라벨, 토큰 접두사 대소문자.
        let cases = [
            ("bad sk-\u{200b}otherprovider123456", "otherprovider123456"),
            (
                "see HTTPS://api.example.com/v1?key=secretvalue123 end",
                "secretvalue123",
            ),
            ("see Http://user:pass1234@api.example.com/v1", "pass1234"),
            ("GET /v1/chat?key=secretvalue123&x=1", "secretvalue123"),
            ("GET /v1?x=1&access_token=tokvalue12345", "tokvalue12345"),
            ("x-goog-api-key: googvalue12345", "googvalue12345"),
            ("\"apiKey\": \"jsonvalue12345\"", "jsonvalue12345"),
            ("client_id=clientvalue123", "clientvalue123"),
            (
                "Cookie: session=cookievalue123; theme=dark",
                "cookievalue123",
            ),
            ("key: plainkeyvalue123", "plainkeyvalue123"),
            ("auth=authvalue12345", "authvalue12345"),
            ("SK-UPPERCASE123456", "UPPERCASE123456"),
            ("Basic basicvalue12345", "basicvalue12345"),
        ];
        for (input, secret) in cases {
            let out = redact_sensitive(input, None);
            assert!(!out.contains(secret), "{input} -> {out}");
        }
        // 현재 키에 서식문자를 끼워 넣어도 지운다.
        assert!(!redact_sensitive(
            "k sk-cur\u{200b}rentkey000000",
            Some(concat!("sk", "-currentkey000000"))
        )
        .contains("currentkey000000"));
        // 일반 문구는 그대로 둔다(과차단 대조).
        let plain = "key 사용량과 token 한도를 확인하세요. monkey: banana";
        assert_eq!(redact_sensitive(plain, None), plain);
    }

    #[test]
    fn redaction_blocks_separator_scheme_label_token_variants_dh2() {
        // DH2 결함4: 구분자·스킴·라벨·토큰 범위 변형 우회.
        let cases = [
            // 구분자 변형
            ("api_key => arrowvalue12345", "arrowvalue12345"),
            ("api_key -> dashvalue12345", "dashvalue12345"),
            ("api_key | pipevalue12345", "pipevalue12345"),
            ("api_key：fullwidth12345", "fullwidth12345"),
            ("api_key%3Dencodedvalue123", "encodedvalue123"),
            ("api_key&#61;entityvalue123", "entityvalue123"),
            ("api_key:\nnewlinevalue12345", "newlinevalue12345"),
            ("password: \"spaced secret phrase\"", "secret phrase"),
            // 스킴 변형
            ("ws://user:wspass12345@api.example.com/v1", "wspass12345"),
            (
                "ftp://user:ftppass12345@files.example.com/x?key=ftpkey12345",
                "ftppass12345",
            ),
            ("see //user:relpass12345@api.example.com/v1", "relpass12345"),
            ("Authorization: token schemetoken12345", "schemetoken12345"),
            (
                "Authorization: ApiKey schemeapikey12345",
                "schemeapikey12345",
            ),
            ("Digest digestvalue12345", "digestvalue12345"),
            // 라벨 변형
            ("authToken: camelvalue12345", "camelvalue12345"),
            ("secretKey=camelvalue23456", "camelvalue23456"),
            ("x_api_key: undervalue12345", "undervalue12345"),
            ("my_token: prefixedvalue123", "prefixedvalue123"),
            ("aws_secret_access_key=awsvalue123456", "awsvalue123456"),
            // 프래그먼트·쿼리 변형
            ("callback#access_token=fragvalue12345&x=1", "fragvalue12345"),
            ("GET /v1?apiKey=queryvalue12345", "queryvalue12345"),
            ("GET /v1?key%3Dqueryvalue23456", "queryvalue23456"),
            // 토큰 범위 변형: 구분자가 끼거나 접두사가 중간에 붙은 키
            (concat!("bad (sk", "-parenvalue123456)"), "parenvalue123456"),
            (concat!("bad :sk", "-colonvalue123456"), "colonvalue123456"),
            ("bad sk-abc:defvalue123456", "defvalue123456"),
            (
                concat!("oauth ya", "29.oauthvalue123456789"),
                "oauthvalue123456789",
            ),
            (
                concat!("secret GOC", "SPX-googlevalue123456"),
                "googlevalue123456",
            ),
            (
                "raw AbCdEfGh12345678IjKlMnOp87654321QrStUvWx",
                "AbCdEfGh12345678",
            ),
        ];
        for (input, secret) in cases {
            let out = redact_sensitive(input, None);
            assert!(!out.contains(secret), "{input} -> {out}");
        }
        // 과차단 대조: 일반 문구·모델명·단어 속 부분 문자열은 유지.
        for plain in [
            "key 사용량과 token 한도를 확인하세요. monkey: banana",
            "Groq 오류 429: openai/gpt-oss-120b 한도 초과",
            "task-force 일정과 risk-free 계획을 확인하세요.",
            "날짜 2026-12-19 시간 04:42:14 기록",
        ] {
            assert_eq!(redact_sensitive(plain, None), plain, "{plain}");
        }
    }

    #[test]
    fn redaction_blocks_encoding_bypasses_ek2() {
        // EK2 결함3: 퍼센트·엔티티·유니코드·전각·공백 분할·점 포함
        // 긴 토큰 변형이 redaction을 빠져나가면 안 된다.
        let cases = [
            // 퍼센트 인코딩(단일·이중·라벨·쿼리)
            ("bad %73%6B%2Dpercentvalue123456", "percentvalue123456"),
            ("bad sk%2Dpercentvalue234567", "percentvalue234567"),
            ("bad %2573%256B%252Ddoublevalue12345", "doublevalue12345"),
            ("api%5Fkey=percentlabel12345", "percentlabel12345"),
            ("GET /v1?%6Bey=percentquery12345", "percentquery12345"),
            // HTML 엔티티(숫자·16진·이름·이중)
            ("bad &#115;&#107;-entityvalue123456", "entityvalue123456"),
            ("bad &#x73;&#x6b;-hexentity1234567", "hexentity1234567"),
            ("api_key&equals;namedentity12345", "namedentity12345"),
            (
                "bad &amp;#115;&amp;#107;-doubleentity123",
                "doubleentity123",
            ),
            ("user&#64;example.com 계정", "example.com"),
            // 유니코드 이스케이프 리터럴·결합 문자·동형이의·수학 영숫자
            (r"bad \u0073\u006b-unicodevalue12345", "unicodevalue12345"),
            (r"bad \u{73}\u{6b}-bracevalue1234567", "bracevalue1234567"),
            (r"bad \x73\x6b-hexescape12345678", "hexescape12345678"),
            ("bad s\u{301}k-combiningvalue1234", "combiningvalue1234"),
            ("bad \u{0455}k-homoglyphvalue12345", "homoglyphvalue12345"),
            (
                "bad \u{1d5cc}\u{1d5c4}-mathvalue12345678",
                "mathvalue12345678",
            ),
            // 전각(토큰·라벨·이메일)
            ("bad ｓｋ－fullwidthvalue123456", "fullwidthvalue123456"),
            ("ａｐｉ＿ｋｅｙ＝fullwidthlabel123", "fullwidthlabel123"),
            ("ｕｓｅｒ＠example.com 계정", "example.com"),
            // 공백 분할(한 글자씩·조각·라벨·긴 토큰)
            ("bad s k - s p a c e d v a l u e 1 2 3 4 5 6", "s p a c e d"),
            ("bad sk- spacedvalue123456", "spacedvalue123456"),
            ("bad sk -spacedvalue234567", "spacedvalue234567"),
            ("a p i _ k e y = spacedlabel12345", "spacedlabel12345"),
            ("raw AbCd EfGh 1234 IjKl MnOp 8765 QrSt UvWx", "AbCd EfGh"),
            // 점 포함 긴 토큰·점 분할 접두사·점 16진수
            (
                "raw AbCdEfGh.12345678.IjKlMnOp.87654321.QrStUvWx",
                "AbCdEfGh.12345678",
            ),
            ("bad s.k.dotvalue123456789", "dotvalue123456789"),
            (
                "id 0123abcd.4567ef89.ab01cdef.23456789",
                "0123abcd.4567ef89",
            ),
        ];
        for (input, secret) in cases {
            let out = redact_sensitive(input, None);
            assert!(!out.contains(secret), "{input} -> {out}");
        }
        // 현재 키의 인코딩형도 지운다.
        assert!(!redact_sensitive(
            "k %73%6B%2Dcurrentkey000000",
            Some(concat!("sk", "-currentkey000000"))
        )
        .contains("currentkey000000"));
        // 과차단 대조: 전각·퍼센트 일반 문구와 영어 문장은 원문 유지.
        for plain in [
            "전각 문구 ｈｅｌｌｏ 와 １００％ 완료를 확인하세요.",
            "진행률 100%25 표기와 %20 공백 표기를 확인하세요.",
            "the quick brown fox jumps over the lazy dog again",
            "Groq 오류 429: openai/gpt-oss-120b 한도 초과",
            "모델 gemini-3.5-flash-lite 와 glm-4.7-flash 를 확인하세요.",
        ] {
            assert_eq!(redact_sensitive(plain, None), plain, "{plain}");
        }
    }

    #[test]
    fn ev2_redaction_multi_layer_and_base64() {
        // 결함1·5: 4중 인코딩과 단일 base64 속 비밀도 마스킹한다.
        let secret = concat!("sk", "-Ab3dEf6hIjKlMnOpQrStUvWx");
        let mut encoded = secret.to_string();
        for _ in 0..4 {
            encoded = encoded.bytes().map(|b| format!("%{b:02X}")).collect();
        }
        let out = redact_sensitive(&format!("bad {encoded}"), None);
        assert!(!out.contains("Ab3dEf6h"), "{out}");
        let out = redact_sensitive("bad c2stQWIzZEVmNmhJaktsTW5PcFFyU3RVdld4 end", None);
        assert!(!out.contains("c2stQWIz"), "{out}");
        assert!(out.contains("[키 제거]"), "{out}");
        // 동형문자 표기도 마스킹한다(결함2).
        let out = redact_sensitive("bad s\u{043a}-Ab3dEf6hIjKlMnOpQrStUvWx", None);
        assert!(!out.contains("Ab3dEf6h"), "{out}");
        // 일반 base64형 문구는 건드리지 않는다.
        let plain = "값 AbCdEfGh1234 확인";
        assert_eq!(redact_sensitive(plain, None), plain);
    }
}
