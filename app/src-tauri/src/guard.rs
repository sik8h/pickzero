//! 비용가드: 허용목록에 없으면 호출 자체를 만들지 않는다. (설계 02, CONTRACT.md)
//! - base_url 호스트 고정(C1): 업체별 공식 호스트 정확 일치만 허용한다.
//!   custom만 임의 https(호출 시 confirm 필수), ollama는 localhost/127.0.0.1만.
//!   URL을 파싱해 판정하므로 userinfo·쿼리·프래그먼트·유사 호스트 우회를 막는다(C2).
//!   저장 시(provider_set_key)와 호출 시(check_call·후보 제외·실호출 직전) 모두 검사한다.
//! - 모델은 접두사·접미사 계열 규칙이 아니라 정확 일치 허용목록만 통과한다.
//!   계열 규칙(`*-flash` 등)은 같은 접미사를 단 유료 모델(예: 유료
//!   `glm-5.3-flash`)과 앞으로 나올 미검증 모델까지 통과시키므로 폐기했다.
//!   허용목록 원본은 providers.manifest.json의 allowModels이며 여기서
//!   도출한다(0.6.0 단일화). 다만 매니페스트 수정만으로 유료 모델이
//!   열리지 않도록 코드 안전 상한(safety_model_ceiling)과 교집합만
//!   통과시킨다. 새 모델은 무료 확인 후 매니페스트와 상한에 함께 추가한다.
//! - 명시 차단 목록(EXPLICIT_DENY + 매니페스트 denyModelPatterns의 정확
//!   항목과 접미사 패턴 `*:접미사`·`*-접미사`)은 허용목록보다 먼저
//!   검사한다(DK2 결함2: deny 와일드카드가 런타임에서 무시되던 문제
//!   해소). deny `*`만은 "허용목록만 통과" 관용구라 그 자체로 차단하지
//!   않는다. 코드 명시 차단은 매니페스트로 지울 수 없다. 격리 차단된
//!   업체(manifest::provider_isolated)는 저장된 주소·모델이 있어도
//!   호출·저장을 막는다(DK2 결함4).
//! - auth.type=login 업체는 미지원으로 명시 차단한다(자리만 마련).
//! - ollama는 로컬 설치 모델만 허용한다. 클라우드 모델명(`*:cloud` 태그
//!   예: `gemma4:cloud`, `*-cloud` 접미사 예: `gpt-oss:120b-cloud`)은
//!   localhost를 거쳐도 Ollama Cloud로 전송돼 과금될 수 있어(2026-10~11
//!   무료 종료·Pay-as-you-go 전환, 2026-12-18 재조사) 명시 차단한다.
//!   별칭(ollama cp·Modelfile FROM)으로 이름을 바꾼 클라우드 모델은
//!   이름만으로 알 수 없어, 실제 호출 직전에 Ollama의 `/api/show`
//!   응답에서 원격 표시 필드(ollama_remote_marked)를 확인하고 표시가
//!   있거나 확인하지 못하면 질문을 보내지 않는다
//!   (chat::call::ensure_ollama_local). 저장 시점에는 Ollama가 꺼져
//!   있을 수 있어 이름 패턴만 본다.
//! - openrouter 업체 칸만 예외: `openrouter/free` 또는
//!   `<업체>/<모델>:free` 형태만(공식 호스트 openrouter.ai에서만 의미가
//!   있는 무료 표기다). custom 칸에서는 임의 `<업체>/<모델>:free`를
//!   통과시키지 않는다(임의 호스트에서는 `:free` 표기가 무료 근거가
//!   되지 않으므로 우회로가 된다).
//! - custom은 다른 업체의 공식 호스트를 쓸 수 없다. 공식 호스트를 custom으로
//!   등록해 그 업체의 정확 허용목록을 우회하는 경로를 막기 위해서다.
//! - custom 모델명도 허용목록 검사를 거친다: 검증된 무료 모델명(전 업체
//!   정확 허용목록 합집합)과 `openrouter/free`만 통과하고, 임의
//!   `<업체>/<모델>:free`를 포함한 그 밖의 모델명은 confirm이 있어도
//!   차단한다. 확인 한 번으로 허용목록을 건너뛰는
//!   경로는 없다. 다만 모델명이 맞아도 임의 호스트의 무료 여부는 보장되지
//!   않으므로 custom은 여전히 조건부다(아래 confirm 필수).
//! - openrouter(`*:free`)·ollama(`*`/`*:cloud`·`*-cloud`)·custom(설명문)의
//!   매니페스트 패턴 표기는 설명용이고 실제 판정 정본은 이 파일의 코드
//!   규칙이다. 매니페스트 패턴만 바꾸면 판정은 바뀌지 않으며,
//!   manifest_pattern_canonical 대조 테스트가 실패해 변경을 드러낸다.
//! - cerebras/custom(조건부): confirm 없으면 COST_GUARD_BLOCKED. confirm은
//!   호출마다 check_call에 다시 전달돼야 하며, 가드는 이전 확인을 기억하지
//!   않는다.
//! - 한계: 가드는 모델명·호스트만 본다. 계정에 결제가 켜져 있으면 무료
//!   한도를 넘긴 호출이 과금될 수 있고, 가드는 계정 결제 상태를 알 수 없다.
//!   그래서 허용목록을 검증된 무료 모델로 좁히고, 매니페스트에
//!   auto-charge-risk 경고를 남긴다.

use crate::error::{cost_confirmable, err, invalid, ApiResult};
use crate::providers::ProviderDef;

fn blocked(message: impl std::fmt::Display) -> String {
    err("COST_GUARD_BLOCKED", message)
}

/// 업체별 공식 호스트. custom/ollama는 None(별도 규칙).
pub fn official_host(provider_id: &str) -> Option<&'static str> {
    Some(match provider_id {
        "gemini" => "generativelanguage.googleapis.com",
        "groq" => "api.groq.com",
        "openrouter" => "openrouter.ai",
        "cloudflare" => "api.cloudflare.com",
        "nvidia" => "integrate.api.nvidia.com",
        "sambanova" => "api.sambanova.ai",
        "glm" => "api.z.ai",
        "cohere" => "api.cohere.com",
        "cerebras" => "api.cerebras.ai",
        _ => return None,
    })
}

/// 고정 업체 공식 주소 경로(매니페스트 baseUrl 경로와 같은 값).
/// 호스트만 맞고 경로가 틀린 주소(예: api.groq.com/v1, /openai/v2,
/// /chat/completions까지 붙인 주소)를 저장 성공으로 두지 않기 위해
/// 경로까지 정확히 대조한다(AL2/BY2/BU2 결함10). 매니페스트 경로를
/// 바꾸면 이 표와 대조하는 테스트가 실패하므로 함께 바꿔야 한다.
/// cloudflare만 계정 구간이 가변이라 템플릿으로 둔다.
/// custom·ollama는 경로 자유(예외 절차는 화면에서 고지한다).
pub fn official_path(provider_id: &str) -> Option<&'static str> {
    Some(match provider_id {
        "gemini" => "/v1beta/openai",
        "groq" => "/openai/v1",
        "openrouter" => "/api/v1",
        "cloudflare" => "/client/v4/accounts/{account}/ai/v1",
        "nvidia" => "/v1",
        "sambanova" => "/v1",
        "glm" => "/api/openai/v1",
        "cohere" => "/v2",
        "cerebras" => "/v1",
        _ => return None,
    })
}

/// 고정 업체 경로 판정. 끝 슬래시 1개는 허용하고, 그 밖의 변형
/// (중복 슬래시·점 구간·퍼센트 인코딩·대소문자 차이)은 허용하지 않는다.
/// cloudflare 계정 구간은 자리표시자가 아닌 단일 구간만 허용한다.
fn official_path_matches(provider_id: &str, path: &str) -> bool {
    let Some(expected) = official_path(provider_id) else {
        return false;
    };
    let path = path.strip_suffix('/').unwrap_or(path);
    if path.contains('%')
        || path.contains("//")
        || path.split('/').any(|seg| seg == "." || seg == "..")
    {
        return false;
    }
    if provider_id == "cloudflare" {
        let Some(account) = path
            .strip_prefix("/client/v4/accounts/")
            .and_then(|rest| rest.strip_suffix("/ai/v1"))
        else {
            return false;
        };
        return !account.is_empty()
            && placeholder_in(account).is_none()
            && account
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~'));
    }
    path == expected
}

/// 주소에 남은 자리표시자(계정ID 등)를 찾는다.
pub fn placeholder_in(base_url: &str) -> Option<&'static str> {
    const PLACEHOLDERS: &[&str] = &[
        "계정ID",
        "{account",
        "{workspace",
        "YOUR_",
        "your-account",
        "<account",
        "ACCOUNT_ID",
    ];
    PLACEHOLDERS
        .iter()
        .find(|p| base_url.contains(**p))
        .copied()
}

struct ParsedUrl {
    scheme: String,
    host: String,
    port: Option<u16>,
    path: String,
}

/// base_url 전용 엄격 파서. 접두사 문자열 비교가 아니라 구조를 나눠 판정한다.
/// 거부: 공백·제어문자·백슬래시, 쿼리(?), 프래그먼트(#), userinfo(@),
/// 호스트의 퍼센트 인코딩·밑줄·빈 라벨, 잘못된 포트.
fn parse_base_url(def: &ProviderDef, base_url: &str) -> ApiResult<ParsedUrl> {
    let bad = |why: &str| {
        invalid(format!(
            "{} API 주소가 올바르지 않습니다({why}). 주소를 확인해 주세요.",
            def.name
        ))
    };
    let base = base_url.trim();
    if base.is_empty() {
        return Err(invalid(format!("{}의 API 주소가 비어 있습니다.", def.name)));
    }
    if base
        .chars()
        .any(|c| c.is_whitespace() || c.is_control() || c == '\\')
    {
        return Err(bad("공백·제어문자·역슬래시 포함"));
    }
    if base.contains('#') {
        return Err(bad("프래그먼트(#) 포함"));
    }
    if base.contains('?') {
        return Err(bad("쿼리(?) 포함"));
    }
    let (scheme_raw, rest) = base
        .split_once("://")
        .ok_or_else(|| bad("https:// 또는 http://로 시작하지 않음"))?;
    let scheme = scheme_raw.to_lowercase();
    if scheme != "https" && scheme != "http" {
        return Err(bad("http/https가 아님"));
    }
    let authority = rest.split('/').next().unwrap_or("");
    let path = match rest.find('/') {
        Some(i) => rest[i..].to_string(),
        None => String::new(),
    };
    if authority.is_empty() {
        return Err(bad("호스트 없음"));
    }
    if authority.contains('@') {
        return Err(bad("사용자정보(@) 포함"));
    }
    if authority.contains('%') {
        return Err(bad("호스트 인코딩 포함"));
    }
    let (host_raw, port_raw): (&str, Option<&str>) =
        if let Some(stripped) = authority.strip_prefix('[') {
            // IPv6 리터럴: [host] 또는 [host]:port
            let (inside, after) = stripped
                .split_once(']')
                .ok_or_else(|| bad("IPv6 대괄호가 닫히지 않음"))?;
            if inside.is_empty()
                || !inside
                    .chars()
                    .all(|c| c.is_ascii_hexdigit() || c == ':' || c == '.')
            {
                return Err(bad("IPv6 호스트 형식 오류"));
            }
            let port = match after {
                "" => None,
                _ => Some(
                    after
                        .strip_prefix(':')
                        .ok_or_else(|| bad("호스트 뒤 형식 오류"))?,
                ),
            };
            (inside, port)
        } else {
            match authority.split_once(':') {
                Some((host, port)) => {
                    if port.contains(':') {
                        return Err(bad("포트 형식 오류"));
                    }
                    (host, Some(port))
                }
                None => (authority, None),
            }
        };
    let port = match port_raw {
        None => None,
        Some(raw) => {
            if raw.is_empty() || !raw.chars().all(|c| c.is_ascii_digit()) {
                return Err(bad("포트 형식 오류"));
            }
            let value: u32 = raw.parse().map_err(|_| bad("포트 형식 오류"))?;
            if !(1..=65535).contains(&value) {
                return Err(bad("포트 범위 오류"));
            }
            Some(value as u16)
        }
    };
    let host = host_raw.to_lowercase();
    if !host.contains(':') {
        // 일반 호스트명/IPv4: 라벨 단위로 검증한다(localhost.evil.com 같은 유사 호스트와 구분).
        if host.is_empty()
            || host.starts_with('.')
            || host.ends_with('.')
            || host.contains("..")
            || !host
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.')
            || host
                .split('.')
                .any(|label| label.is_empty() || label.starts_with('-') || label.ends_with('-'))
        {
            return Err(bad("호스트 형식 오류"));
        }
    }
    Ok(ParsedUrl {
        scheme,
        host,
        port,
        path,
    })
}

/// custom 주소로 쓸 수 없는 로컬·사설·예약 호스트 판정.
/// 표기 변형까지 막는다: localhost·*.localhost, 127.0.0.0/8 전체와
/// inet_aton 축약형(127.1, 127.0.1), 0.0.0.0/8, 사설망(10/8,
/// 172.16/12, 192.168/16), 링크로컬(169.254/16), CGNAT(100.64/10),
/// 문서·벤치마크 대역, 멀티캐스트·예약 대역, 단일 정수·16진 표기
/// (2130706433, 0x7f000001), IPv6 루프백·미지정·링크/유니크/사이트
/// 로컬(fec0::/10)·2001::/23 잔여 특수대역·문서용 3fff::/20·IPv4 변환
/// (::ffff:0:0/96)과 IPv4 사상 표기(::ffff:127.0.0.1, ::ffff:7f00:1).
/// 키를 내 PC·내부망으로 보내는 경로와 로컬 모델 우회를 함께 막는다.
fn is_local_or_private_host(host: &str) -> bool {
    if host == "localhost" || host.ends_with(".localhost") {
        return true;
    }
    if host.contains(':') {
        return ipv6_is_local_or_private(host);
    }
    match parse_ipv4_loose(host) {
        Some(ip) => ipv4_is_local_or_private(ip),
        None => false,
    }
}

/// inet_aton식 IPv4 표기를 32비트 값으로 바꾼다. 일반 호스트명이면 None.
/// 허용 표기: a.b.c.d / a.b.c(c는 16비트) / a.b(b는 24비트) / a(32비트),
/// 각 조각은 10진·0x16진·0접두 8진.
fn parse_ipv4_loose(host: &str) -> Option<u32> {
    let parts: Vec<&str> = host.split('.').collect();
    if parts.is_empty() || parts.len() > 4 {
        return None;
    }
    let mut nums: Vec<u64> = Vec::new();
    for part in &parts {
        if part.is_empty() {
            return None;
        }
        let value = if let Some(hex) = part.strip_prefix("0x") {
            if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) {
                return None;
            }
            u64::from_str_radix(hex, 16).ok()?
        } else if part.len() > 1 && part.starts_with('0') {
            if !part.chars().all(|c| ('0'..='7').contains(&c)) {
                return None;
            }
            u64::from_str_radix(part, 8).ok()?
        } else {
            if !part.chars().all(|c| c.is_ascii_digit()) {
                return None;
            }
            part.parse::<u64>().ok()?
        };
        nums.push(value);
    }
    // 앞 조각들은 각 8비트, 마지막 조각은 남은 비트를 채운다(inet_aton).
    let n = nums.len();
    for (i, v) in nums.iter().enumerate() {
        let bits = if i + 1 == n { 8 * (5 - n) } else { 8 };
        if *v >= (1u64 << bits) {
            return None;
        }
    }
    let mut ip: u32 = 0;
    for (i, v) in nums.iter().enumerate() {
        if i + 1 == n {
            ip |= *v as u32;
        } else {
            ip |= (*v as u32) << (24 - 8 * i);
        }
    }
    Some(ip)
}

fn ipv4_is_local_or_private(ip: u32) -> bool {
    let a = ip >> 24;
    let b = (ip >> 16) & 0xff;
    let c = (ip >> 8) & 0xff;
    let d = ip & 0xff;
    // IETF 특수 대역 중 전역 도달 가능으로 등록된 애니캐스트
    // (192.0.0.9 PCP·192.0.0.10 TURN)는 오차단하지 않는다(DH2).
    // AS112(192.31.196.0/24·192.175.48.0/24)·AMT(192.52.193.0/24)도
    // 전역 대역이라 아래 차단 목록에 넣지 않는다.
    if a == 192 && b == 0 && c == 0 && matches!(d, 9 | 10) {
        return false;
    }
    matches!(a, 0 | 10 | 127)
        || (a == 172 && (16..=31).contains(&b))
        || (a == 192 && b == 168)
        || (a == 169 && b == 254)
        || (a == 100 && (64..=127).contains(&b))
        // 192.0.0.0/24(IETF 프로토콜 할당: 서비스 연속성·더미·
        // NAT64 DNS64 192.0.0.170/171 포함)와 문서용 TEST-NET
        // 3종은 /24 단위로만 막는다. 종전 /16 차단은 같은 /16 안의
        // 정상 공인 주소(예: 203.0.1.1)까지 막는 오차단이었다(DH2).
        || (a == 192 && b == 0 && (c == 0 || c == 2))
        || (a == 198 && (b == 18 || b == 19))
        || (a == 198 && b == 51 && c == 100)
        || (a == 203 && b == 0 && c == 113)
        // 폐기된 6to4 릴레이 애니캐스트 192.88.99.0/24(DH2).
        || (a == 192 && b == 88 && c == 99)
        || a >= 224 // 멀티캐스트·예약(240/4)·브로드캐스트
}

/// DNS 해석 결과 IP가 로컬·사설·예약 대역인지 판정한다(BD2).
/// custom 호스트명이 공개 이름이어도 해석 결과가 내부망이면
/// DNS 재바인딩으로 키가 내부로 새므로, 실제 연결 직전 리졸버가
/// 이 판정으로 주소를 걸러낸다. NAT64·6to4·Teredo처럼 IPv4를
/// 품은 대역은 품은 주소와 무관하게 전부 막는다(변환 경유 우회 차단).
pub(crate) fn resolved_ip_blocked(ip: std::net::IpAddr) -> bool {
    match ip {
        std::net::IpAddr::V4(v4) => ipv4_is_local_or_private(u32::from(v4)),
        std::net::IpAddr::V6(v6) => ipv6_groups_blocked(v6.segments()),
    }
}

/// IPv6 16비트 그룹 8개의 로컬·사설·예약·IPv4 내장 대역 판정.
fn ipv6_groups_blocked(groups: [u16; 8]) -> bool {
    if groups.iter().all(|g| *g == 0) {
        return true; // :: 미지정 주소
    }
    if groups[..7].iter().all(|g| *g == 0) && groups[7] == 1 {
        return true; // ::1 루프백
    }
    // NAT64 잘 알려진 접두사 64:ff9b::/96과 로컬용 64:ff9b:1::/48은
    // 끝 32비트에 IPv4를 품어 변환기를 거쳐 내부망에 닿을 수 있다.
    // 품은 주소가 공개여도 변환 경로 자체를 막는다(BD2).
    if groups[0] == 0x0064 && groups[1] == 0xff9b {
        return true;
    }
    // 6to4 2002::/16(그룹1·2에 IPv4 내장)·Teredo 2001:0000::/32도
    // 터널·변환 경유 우회로가 될 수 있어 대역 전체를 막는다.
    if groups[0] == 0x2002 || (groups[0] == 0x2001 && groups[1] == 0x0000) {
        return true;
    }
    // 폐기용 100::/64, 문서용 2001:db8::/32.
    if (groups[0] == 0x0100 && groups[1] == 0 && groups[2] == 0 && groups[3] == 0)
        || (groups[0] == 0x2001 && groups[1] == 0x0db8)
    {
        return true;
    }
    // IETF 프로토콜 할당 2001::/23의 잔여 특수대역(DH2): Teredo
    // 2001::/32·벤치마크 2001:2::/48·ORCHIDv2 2001:20::/28·
    // 드론 식별 2001:30::/28 등 전역 도달 불가 대역이 여기 모여
    // 있어 /23 전체를 막되, 전역 도달 가능으로 등록된 예외
    // (2001:1::1 PCP·2001:1::2 TURN 애니캐스트, 2001:3::/32 AMT,
    // 2001:4:112::/48 AS112)는 오차단하지 않는다.
    if groups[0] == 0x2001 && (groups[1] & 0xfe00) == 0 {
        let global_exception = (groups[1] == 0x0001
            && groups[2..7].iter().all(|g| *g == 0)
            && matches!(groups[7], 1 | 2))
            || (groups[1] == 0x0003)
            || (groups[1] == 0x0004 && groups[2] == 0x0112);
        return !global_exception;
    }
    // SRv6 SID 5f00::/16도 전역 도달 불가 특수대역이다(DH2).
    if groups[0] == 0x5f00 {
        return true;
    }
    // 문서용 3fff::/20(RFC 9637, EK2): 2001:db8::/32와 같은 문서
    // 전용 대역이라 전역 도달 불가다. /20이라 첫 그룹 3fff에 둘째
    // 그룹 상위 4비트가 0인 범위(3fff:0fff::까지)만 막고, 경계
    // 밖(3fff:1000::·3ffe::)은 정상 공인 대역이라 막지 않는다.
    if groups[0] == 0x3fff && (groups[1] & 0xf000) == 0 {
        return true;
    }
    // IPv4 사상(::ffff:a.b.c.d)은 안쪽 IPv4로 판정하고, IPv4 호환
    // (::a.b.c.d, ::/96)은 폐기된 표기라 안쪽 주소와 무관하게 막는다.
    // IPv4 변환(::ffff:0:a.b.c.d, ::ffff:0:0/96, SIIT)은 변환기를
    // 거치는 경로라 품은 주소가 공개여도 전부 막는다(DH2).
    if groups[..4].iter().all(|g| *g == 0) && groups[4] == 0xffff && groups[5] == 0 {
        return true;
    }
    if groups[..5].iter().all(|g| *g == 0) {
        if groups[5] == 0xffff {
            let ip = ((groups[6] as u32) << 16) | groups[7] as u32;
            if ipv4_is_local_or_private(ip) {
                return true;
            }
        } else if groups[5] == 0 {
            return true;
        }
    }
    let first = groups[0];
    (first & 0xffc0) == 0xfe80 // fe80::/10 링크로컬
        || (first & 0xffc0) == 0xfec0 // fec0::/10 폐기된 사이트로컬(DH2)
        || (first & 0xfe00) == 0xfc00 // fc00::/7 유니크로컬
        || (first & 0xff00) == 0xff00 // ff00::/8 멀티캐스트
}

/// IPv6 리터럴(대괄호 안쪽) 로컬·사설 판정. `::` 축약과 끝의
/// IPv4 표기(::ffff:127.0.0.1)를 펼친 뒤 판정한다.
fn ipv6_is_local_or_private(host: &str) -> bool {
    let mut text = host.to_string();
    if let Some(dot) = text.rfind('.') {
        // 끝 조각이 IPv4 표기면 두 개의 16비트 그룹으로 바꾼다.
        let start = text[..dot].rfind(':').map(|i| i + 1).unwrap_or(0);
        if let Some(ip) = parse_ipv4_loose(&text[start..]) {
            text = format!(
                "{}:{:x}:{:x}",
                &text[..start.saturating_sub(1)],
                ip >> 16,
                ip & 0xffff
            );
        } else {
            return true; // 해석 불가한 IPv6 표기는 안전하게 막는다.
        }
    }
    let groups: Vec<u16> = if let Some((left, right)) = text.split_once("::") {
        let parse_side = |side: &str| -> Option<Vec<u16>> {
            if side.is_empty() {
                return Some(Vec::new());
            }
            side.split(':')
                .map(|g| u16::from_str_radix(g, 16).ok())
                .collect()
        };
        let (Some(l), Some(r)) = (parse_side(left), parse_side(right)) else {
            return true;
        };
        if l.len() + r.len() > 8 {
            return true;
        }
        let mut g = l;
        g.resize(8 - r.len(), 0);
        g.extend(r);
        g
    } else {
        let parsed: Option<Vec<u16>> = text
            .split(':')
            .map(|g| u16::from_str_radix(g, 16).ok())
            .collect();
        match parsed {
            Some(g) if g.len() == 8 => g,
            _ => return true,
        }
    };
    let Ok(groups) = <[u16; 8]>::try_from(groups) else {
        return true;
    };
    ipv6_groups_blocked(groups)
}

/// 키를 보낼 주소 검증(C1/C2).
/// - 고정 업체: https + 공식 호스트 정확 일치 + 포트 없음/443만
///   + 매니페스트 기준 공식 경로 정확 일치(cloudflare 계정 구간만 가변).
///   경로 오입력을 저장 성공으로 두면 호출 때에야 실패하므로 저장·호출
///   양쪽에서 막는다. custom·ollama는 경로 검증을 하지 않는 예외다.
/// - ollama: localhost/127.0.0.1 정확 일치만(http/https, 포트 자유).
/// - custom: 임의 공개 호스트 https만(로컬·사설·예약 표기는
///   is_local_or_private_host로 차단. 모델명 허용목록은 check_model,
///   호출 시 confirm은 check_call에서 강제).
pub fn check_base_url(def: &ProviderDef, base_url: &str) -> ApiResult<()> {
    check_auth(def)?;
    let url = parse_base_url(def, base_url)?;
    match def.id {
        "ollama" => {
            if url.host == "localhost" || url.host == "127.0.0.1" {
                Ok(())
            } else {
                Err(blocked(format!(
                    "비용·키 보호: {} 주소는 내 PC(localhost 또는 127.0.0.1)만 허용합니다. 입력한 주소로는 호출을 막았습니다.",
                    def.name
                )))
            }
        }
        "custom" => {
            if url.scheme != "https" {
                return Err(blocked(format!(
                    "키 보호: {} 주소는 https만 허용합니다. 키가 평문으로 나가는 http 주소는 막았습니다.",
                    def.name
                )));
            }
            // 다른 업체의 공식 호스트를 custom으로 등록하면 그 업체의 정확
            // 허용목록을 우회할 수 있다(예: api.z.ai + 유료 glm-5.3-flash).
            // 공식 업체는 전용 칸으로만 쓰고 custom으로는 막는다.
            if crate::providers::PROVIDERS
                .iter()
                .filter_map(|p| official_host(p.id))
                .any(|host| host == url.host)
            {
                return Err(blocked(format!(
                    "비용 방지: {} 주소로 다른 업체의 공식 호스트를 쓸 수 없습니다. 그 업체 전용 칸에 등록해야 무료 허용 모델 검사를 받습니다.",
                    def.name
                )));
            }
            if is_local_or_private_host(&url.host) {
                return Err(blocked(format!(
                    "비용·키 보호: {} 주소로 내 PC 주소를 쓸 수 없습니다. 로컬 모델은 Ollama 칸을 쓰세요.",
                    def.name
                )));
            }
            Ok(())
        }
        _ => {
            let expected = official_host(def.id).unwrap_or("");
            if url.scheme == "https"
                && url.host == expected
                && matches!(url.port, None | Some(443))
                && !official_path_matches(def.id, &url.path)
            {
                if let Some(ph) = placeholder_in(base_url) {
                    return Err(blocked(format!(
                        "{} 주소에 자리표시자({ph})가 남아 있습니다. 본인 계정 주소로 바꿔야 호출할 수 있습니다.",
                        def.name
                    )));
                }
                // 호스트는 맞지만 경로가 틀린 경우를 따로 알려, 사용자가
                // 기본 주소로 되돌릴 수 있게 한다(입력 원문은 넣지 않는다).
                let want = if def.id == "cloudflare" {
                    "https://api.cloudflare.com/client/v4/accounts/<본인 계정ID>/ai/v1".to_string()
                } else {
                    format!("https://{expected}{}", official_path(def.id).unwrap_or(""))
                };
                Err(blocked(format!(
                    "주소 경로 오류: {} 주소의 호스트는 맞지만 경로가 공식 경로와 다릅니다. 기본 주소({want}) 그대로 써 주세요. 경로를 고쳐 저장하면 호출이 실패하므로 저장을 막았습니다.",
                    def.name
                )))
            } else if url.scheme == "https"
                && url.host == expected
                && matches!(url.port, None | Some(443))
            {
                Ok(())
            } else {
                Err(blocked(format!(
                    "키 보호: {} 주소는 공식 호스트({expected})의 https 주소만 허용합니다. 입력한 주소로는 키를 보내지 않도록 막았습니다.",
                    def.name
                )))
            }
        }
    }
}

/// 명시 차단 모델(소문자 정확 일치). 허용목록보다 먼저 검사한다.
/// 무료 계열과 이름이 닮은 유료 모델을 이름으로 못 박아 막는다.
/// custom에도 적용한다. ollama 클라우드 모델은 아래 패턴 검사로 따로 막는다.
/// 코드 안전 한계라 매니페스트 수정으로 지울 수 없다.
pub(crate) const EXPLICIT_DENY: &[&str] = &[
    // Z.ai 유료 모델. `-flash` 접미사만 보면 무료 Flash로 오인해 통과했다.
    "glm-5.3-flash",
];

/// 업체별 허용 모델 안전 상한(소문자 정확 일치). 허용목록 원본은
/// 매니페스트 allowModels이고, 실제 통과는 매니페스트 목록과 이 상한의
/// 교집합만이다. 매니페스트에 유료·미검증 모델을 넣어도 상한 밖이면
/// 차단되므로, 새 모델은 무료 확인 후 매니페스트와 상한에 함께 추가한다.
/// 접두사·접미사 계열 규칙은 유료·미검증 모델까지 통과시켜 쓰지 않는다.
pub(crate) fn safety_model_ceiling(provider_id: &str) -> &'static [&'static str] {
    match provider_id {
        "gemini" => &["gemini-3.5-flash-lite"],
        "groq" => &["openai/gpt-oss-120b"],
        "cloudflare" => &["@cf/openai/gpt-oss-120b"],
        "nvidia" => &["openai/gpt-oss-120b"],
        "sambanova" => &["gpt-oss-120b", "gemma-4-31b-it"],
        "glm" => &["glm-4.7-flash", "glm-4.5-flash", "glm-4.6v-flash"],
        "cohere" => &["command-a-03-2025"],
        "cerebras" => &["gpt-oss-120b"],
        _ => &[],
    }
}

/// 매니페스트 allowModels(소문자). 업체 정보 원본에서 도출한다.
/// 매니페스트에 업체가 없으면 빈 목록이라 정확 허용 검사가 전부 막힌다
/// (폴백 시 보수 동작).
fn manifest_allow_models(provider_id: &str) -> Vec<String> {
    crate::manifest::typed_for(provider_id)
        .map(|m| m.allow_models.iter().map(|s| s.to_lowercase()).collect())
        .unwrap_or_default()
}

/// 정확 허용 판정: 매니페스트 허용목록과 코드 안전 상한 양쪽에 있어야
/// 통과한다. 어느 한쪽만 넓혀서는 모델이 열리지 않는다.
fn exact_allowed(ceiling: &[&str], manifest_allow: &[String], lower: &str) -> bool {
    ceiling.contains(&lower) && manifest_allow.iter().any(|m| m == lower)
}

/// 매니페스트 denyModelPatterns 전체(소문자). 정확 항목과 접미사
/// 패턴을 모두 런타임에 적용한다(DK2 결함2).
fn manifest_deny_patterns(provider_id: &str) -> Vec<String> {
    crate::manifest::typed_for(provider_id)
        .map(|m| {
            m.deny_model_patterns
                .iter()
                .map(|s| s.to_lowercase())
                .collect()
        })
        .unwrap_or_default()
}

/// deny 패턴이 모델명(소문자)에 걸리는지. 정확 이름은 정확 일치,
/// `*:접미사`·`*-접미사`는 접미사 일치다. `*` 하나는 "허용목록만
/// 통과" 관용구라 그 자체로는 차단하지 않는다(허용목록 검사가
/// 나머지를 막는다). 그 밖의 와일드카드 문법은 매니페스트 검증에서
/// 거부되므로 여기서는 걸리지 않는 것으로 본다.
pub(crate) fn deny_pattern_matches(pattern: &str, lower: &str) -> bool {
    if pattern == "*" {
        return false;
    }
    match pattern.strip_prefix('*') {
        Some(suffix) if suffix.len() > 1 => lower.ends_with(suffix),
        Some(_) => false,
        None => pattern == lower,
    }
}

/// 매니페스트 deny가 모델명을 막는지. custom은 전 업체 deny를 합쳐
/// 본다(ollama 클라우드 접미사 패턴 포함). 격리 업체의 deny도
/// 보수적으로 그대로 적용한다.
fn manifest_denied(provider_id: &str, lower: &str) -> bool {
    if provider_id == "custom" {
        crate::providers::PROVIDERS.iter().any(|p| {
            manifest_deny_patterns(p.id)
                .iter()
                .any(|pattern| deny_pattern_matches(pattern, lower))
        })
    } else {
        manifest_deny_patterns(provider_id)
            .iter()
            .any(|pattern| deny_pattern_matches(pattern, lower))
    }
}

/// auth.type=login은 미지원이다. 조용히 api_key로 취급하지 않고 명시
/// 차단한다(자리만 마련, 실제 로그인 연동은 별도 승인·구현 필요).
fn check_auth(def: &ProviderDef) -> ApiResult<()> {
    if def.auth == crate::manifest::AuthKind::Login {
        return Err(blocked(format!(
            "{}은(는) 로그인 방식(auth.type=login) 업체라 아직 지원하지 않습니다. 호출을 막았습니다.",
            def.name
        )));
    }
    Ok(())
}

/// OpenRouter 무료 표기 형태 검사: `openrouter/free` 또는
/// `<업체>/<모델>:free`(콜론은 `:free` 하나만, 공백·제어문자 금지).
fn openrouter_free(lower: &str) -> bool {
    if lower == "openrouter/free" {
        return true;
    }
    let Some(base) = lower.strip_suffix(":free") else {
        return false;
    };
    if base.contains(':') || base.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return false;
    }
    match base.split_once('/') {
        Some((vendor, model)) => !vendor.is_empty() && !model.is_empty() && !model.contains('/'),
        None => false,
    }
}

/// custom 모델명 허용 판정. 임의 호스트라 업체별 허용목록을 그대로 쓸 수
/// 없으므로, 검증된 무료 모델명 전체(전 업체 정확 허용목록 합집합)와
/// `openrouter/free`만 통과시킨다. 임의 `<업체>/<모델>:free`는 임의
/// 호스트에서 무료 근거가 되지 않으므로 통과시키지 않는다(예:
/// `openai/gpt-4o:free`를 임의 호스트에 붙이는 우회 차단). 그 밖의
/// 모델명은 유료·미검증으로 보고 confirm이 있어도 막는다(확인 한 번으로
/// 허용목록 우회 불가). 모델명이 맞아도 그 호스트가 무료라는 보장은
/// 없어 custom은 조건부 confirm이 여전히 필수다.
fn custom_model_allowed(lower: &str) -> bool {
    if lower == "openrouter/free" {
        return true;
    }
    // 합집합도 매니페스트에서 도출하되, 각 업체의 코드 안전 상한 안에
    // 드는 항목만 센다(openrouter *:free·ollama *·custom 설명문은 상한이
    // 비어 있어 자연히 제외된다).
    crate::providers::PROVIDERS.iter().any(|p| {
        !p.isolated
            && !crate::manifest::provider_isolated(p.id)
            && exact_allowed(
                safety_model_ceiling(p.id),
                &manifest_allow_models(p.id),
                lower,
            )
    })
}

/// Ollama 클라우드 모델명 패턴(소문자 기준). 공식 명명 규칙 두 가지:
/// `:cloud` 태그(예: `gemma4:cloud`)와 `-cloud` 접미사(예:
/// `gpt-oss:120b-cloud`). localhost 경유라도 클라우드로 전송·과금되므로
/// 로컬 칸에서 차단한다. `cloudy` 등 접미사가 아닌 이름은 막지 않는다.
/// 별칭으로 바꾼 클라우드 모델은 이 판정으로 알 수 없으므로, 감지·호출
/// 직전에는 ollama_remote_marked로 응답의 원격 표시를 함께 본다.
pub(crate) fn ollama_cloud_model(lower: &str) -> bool {
    lower.ends_with(":cloud") || lower.ends_with("-cloud")
}

/// Ollama 응답(`/api/tags` 항목·`/api/show`)이 원격(클라우드) 모델임을
/// 스스로 표시하는지 본다. 원격 호스트·원격 모델명을 담은 필드가 비어
/// 있지 않게 있으면 이름이 별칭으로 바뀌어 있어도 클라우드로 취급한다.
pub(crate) fn ollama_remote_marked(item: &serde_json::Value) -> bool {
    const REMOTE_FIELDS: &[&str] = &["remote_host", "remote_model", "remoteHost", "remoteModel"];
    REMOTE_FIELDS.iter().any(|field| match item.get(field) {
        Some(serde_json::Value::String(s)) => !s.trim().is_empty(),
        Some(serde_json::Value::Bool(b)) => *b,
        Some(serde_json::Value::Null) | None => false,
        Some(_) => true,
    })
}

/// 호출 직전 `/api/show` 확인 결과.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OllamaShowVerdict {
    /// 원격 표시가 없다(또는 그 이름의 모델이 없어 호출도 실패한다).
    NotRemote,
    /// 원격(클라우드) 모델이라 질문이 PC 밖으로 나간다.
    Remote,
    /// 응답을 해석하지 못했다. 로컬로 단정하지 않는다.
    Unverified,
}

/// `/api/show` 응답 판정. 404·405는 Ollama에 그 모델이 없거나
/// `/api/show`가 없는 로컬 OpenAI 호환 서버라 막지 않는다(Ollama라면
/// 이어지는 호출도 같은 이름을 찾지 못해 실패한다). 그 밖의 오류·
/// 해석 불가 응답은 확인 실패로 본다.
pub(crate) fn ollama_show_verdict(status: u16, body: &str) -> OllamaShowVerdict {
    match status {
        200..=299 => match serde_json::from_str::<serde_json::Value>(body) {
            Ok(value) if value.is_object() => {
                if ollama_remote_marked(&value) {
                    OllamaShowVerdict::Remote
                } else {
                    OllamaShowVerdict::NotRemote
                }
            }
            _ => OllamaShowVerdict::Unverified,
        },
        404 | 405 => OllamaShowVerdict::NotRemote,
        _ => OllamaShowVerdict::Unverified,
    }
}

/// 패턴형 업체 3곳의 매니페스트 표기 정본(allowModels, denyModelPatterns).
/// 실제 판정은 코드 규칙(openrouter_free·ollama_cloud_model·
/// custom_model_allowed)이 하고, 매니페스트 표기는 설명용이다. 표기를
/// 바꾸면 이 상수와 대조하는 테스트가 실패하므로 코드 규칙과 함께
/// 바꿔야 한다(조용한 불일치 방지).
pub(crate) fn manifest_pattern_canonical(
    provider_id: &str,
) -> Option<(&'static [&'static str], &'static [&'static str])> {
    Some(match provider_id {
        "openrouter" => (&["openrouter/free", "*:free"], &["*"]),
        "ollama" => (&["*"], &["*:cloud", "*-cloud"]),
        "custom" => (&["사용자가 무료 쿼터 확인한 모델만 수동 등록"], &["*"]),
        _ => return None,
    })
}

fn model_allowed(def: &ProviderDef, lower: &str) -> bool {
    match def.id {
        "openrouter" => openrouter_free(lower),
        // 로컬 설치 모델만 허용한다. 클라우드 모델명은 과금 경로라 차단.
        "ollama" => !ollama_cloud_model(lower),
        // custom도 허용목록 검사를 거친다. 명시 차단 목록은 check_model에서
        // 이 판정보다 먼저 적용된다.
        "custom" => custom_model_allowed(lower),
        // 정확 허용목록 업체: 매니페스트 allowModels ∩ 코드 안전 상한.
        _ => exact_allowed(
            safety_model_ceiling(def.id),
            &manifest_allow_models(def.id),
            lower,
        ),
    }
}

/// 모델·주소 검사(키 저장 시점 + 후보 제외 판정에 쓴다). 조건부 확인은 check_call에서 한다.
pub fn check_model(def: &ProviderDef, base_url: &str, model: &str) -> ApiResult<()> {
    check_auth(def)?;
    // 격리 차단 업체는 저장된 주소·모델이 남아 있어도 호출·저장을
    // 막는다(DK2 결함4). 다른 업체에는 영향을 주지 않는다.
    if def.isolated || crate::manifest::provider_isolated(def.id) {
        return Err(blocked(format!(
            "{}은(는) 업체 정보(매니페스트) 검증에 실패해 격리 차단 중이라 호출할 수 없습니다. 다른 업체는 정상 사용할 수 있습니다. 앱을 다시 설치하거나, 소스로 빌드했다면 저장소의 최신 소스로 다시 빌드해 주세요.",
            def.name
        )));
    }
    let base = base_url.trim();
    let model = model.trim();
    if base.is_empty() || model.is_empty() {
        return Err(blocked(format!(
            "{}의 API 주소와 모델명이 비어 있어 호출을 막았습니다.",
            def.name
        )));
    }
    if let Some(ph) = placeholder_in(base) {
        return Err(blocked(format!(
            "{} 주소에 자리표시자({ph})가 남아 있습니다. 본인 계정 주소로 바꿔야 호출할 수 있습니다.",
            def.name
        )));
    }
    // 저장돼 있던 주소라도 호출 후보 단계에서 호스트를 다시 검사한다(C1).
    check_base_url(def, base)?;
    let lower = model.to_lowercase();
    // Ollama 클라우드 모델은 localhost 경유라도 외부 전송·과금 경로다.
    // 허용목록·조건부 확인보다 먼저 명시 차단한다(confirm 우회 없음).
    if def.id == "ollama" && ollama_cloud_model(&lower) {
        return Err(blocked(
            "비용 방지: 입력한 모델은 이름 패턴 기준 Ollama 클라우드 모델이라 차단했습니다. 내 PC 주소(localhost)를 거쳐도 Ollama Cloud로 전송되며, 무료 종료 후 사용량 과금(Pay-as-you-go) 대상입니다. 이 칸은 로컬 설치 모델만 쓸 수 있습니다. 별칭으로 바꾼 클라우드 모델은 저장할 때는 알 수 없지만, 호출 직전에 Ollama의 원격 표시를 확인해 차단합니다."
        ));
    }
    // 명시 차단이 허용목록·조건부 확인보다 먼저다(custom 우회 포함).
    // 코드 명시 차단(EXPLICIT_DENY)에 더해 매니페스트 denyModelPatterns의
    // 정확 항목과 접미사 패턴을 모두 적용한다(DK2 결함2). custom은 전
    // 업체 deny를 합쳐 보고, ollama에도 매니페스트 deny를 적용한다
    // (코드 명시 차단은 로컬 무료 모델 오차단을 피해 ollama 제외 유지).
    let explicit_denied = def.id != "ollama" && EXPLICIT_DENY.contains(&lower.as_str());
    if explicit_denied || manifest_denied(def.id, &lower) {
        return Err(blocked(
            "비용 방지: 입력한 모델은 유료 모델이라 명시 차단 목록에 있습니다. 무료 허용 모델로 바꿔야 호출할 수 있습니다."
        ));
    }
    if !model_allowed(def, &lower) {
        if def.id == "custom" {
            return Err(blocked(format!(
                "비용 방지: {} 칸도 무료 허용 모델명 검사를 거칩니다. 입력한 모델은 검증된 무료 모델명 허용목록(전 업체 정확 허용목록 합집합·openrouter/free)에 없어 차단했습니다. 임의 업체/모델:free 표기는 이 칸에서 무료 근거가 되지 않습니다. 비용 경고를 확인(confirm)해도 이 모델명은 통과할 수 없습니다. 무료가 확인된 모델명으로 바꾸거나, 그 업체 전용 칸을 쓰세요.",
                def.name
            )));
        }
        return Err(blocked(format!(
            "비용 방지: {}는 무료 허용 모델만 쓸 수 있습니다. 입력한 모델은 허용목록에 없어 호출을 막았습니다.",
            def.name
        )));
    }
    Ok(())
}

/// 실제 호출 직전 검사. 조건부 업체는 사용자 확인(confirm)이 없으면 차단한다.
/// confirm이 있어도 명시 차단·정확 허용목록·호스트 검사는 그대로 적용된다
/// (check_model이 먼저 실행되므로 확인 한 번으로 우회할 수 없다).
pub fn check_call(def: &ProviderDef, base_url: &str, model: &str, confirm: bool) -> ApiResult<()> {
    check_model(def, base_url, model)?;
    if def.conditional && !confirm {
        // BR2: 확인하면 진행 가능한 조건부 차단만 표식을 단다. 위
        // check_model의 경성 차단(모델·주소)은 표식이 없어 화면이
        // 확인 창을 내지 않는다.
        if def.id == "custom" {
            return Err(cost_confirmable(format!(
                "강한 비용 경고: {} 칸은 모델명이 무료 허용목록을 통과해도 입력한 호스트가 무료라는 보장이 없습니다. 그 호스트의 요금 정책에 따라 매 호출마다 과금될 수 있습니다. 이 경고를 호출할 때마다 확인(confirm)해야 호출할 수 있습니다.",
                def.name
            )));
        }
        return Err(cost_confirmable(format!(
            "{}은(는) 무료가 보장되지 않는 조건부 업체입니다. 체험 만료·결제수단 등록 상태에 따라 자동 과금될 수 있어, 비용 경고를 확인해야 호출할 수 있습니다.",
            def.name
        )));
    }
    Ok(())
}

#[cfg(test)]
mod tests;
