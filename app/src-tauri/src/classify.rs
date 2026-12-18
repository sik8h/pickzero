//! 24분야 분류 3층 신호 + 학습형 결합 헤드 + 보조태그 5종.
//! (설계 05, CONTRACT.md)
//!
//! 1층 키워드: 매치한 키워드 길이(문자 수) 합산 — 긴/구체적인 구절
//! 매치가 짧은 일반 단어 매치보다 우선한다. 동점이면 규칙 배열
//! 순서가 우선순위다(구체적인 분야를 앞에 둔다).
//! 2층 프로토타입: 분야별 예시문장(26~40문장, 총 762문장)과의 문자 2~3그램
//! TF-IDF 코사인 유사도(`classify_proto`). 키워드가 없는 일상
//! 표현(증상만 말하기, 어미·조사 변형)을 구제한다.
//! 3층 임베딩(0.5.0): 트랜스포머 임베딩 모델(`embed`,
//! ibm-granite/granite-embedding-97m-multilingual-r2, Apache-2.0,
//! 384차원 ONNX int8 동봉)로 같은 예시문장과의 의미 유사도를 잰다.
//! 바꿔 말하기·동의어 표현에서 2층의 글자 닮음을 보완한다.
//! 세 층 모두 외부 API 없이 로컬에서만 계산한다.
//!
//! 결합(2026-12-18 교체): 기존 손규칙 결합(가중합+강한키워드
//! 확정+임베딩 해제)은 학습형 결합 헤드(다항 로지스틱 회귀,
//! 분야 공유 가중치 14개, HEAD_WEIGHTS)로 교체했다. 특징은
//! 키워드·프로토타입·임베딩·인접 쌍 구분 신호의 절대값과
//! 상대 우위, 그리고 질의 임베딩 선형 프로브 점수다. 프로브는
//! 분야 중심·최대문장 코사인이 버리는 임베딩 방향 정보를
//! 릿지 회귀로 읽어낸 신호로, 가중치는 사전계산 파일 프로브
//! 구간에 동봉한다(`embed` 모듈 문서). 초기 학습은 개발셋
//! 120문항+신호 증강만 썼으나, 홀드아웃9 측정(Top1 75/86·
//! Top3 81/86, 합격선 미달) 뒤 홀드아웃9까지 개발셋으로
//! 강등해, 재학습 데이터는 개발셋과 강등된 홀드아웃1~9 전체
//! 712문항+신호 증강이다(상세는 HEAD_WEIGHTS 위 주석).
//! 홀드아웃10 측정(Top1 73/82·Top3 78/82, 합격선 미달) 뒤에도
//! 홀드아웃10 문항은 열람하지 않고 강등 세트 교차검증만으로
//! 프로브 특징을 더해 재학습했다. 따라서 강등 세트 수치는
//! 참고 수치일 뿐 합격 판정이 아니며, 합격 판정은 새
//! 홀드아웃을 독립 작성·동결 뒤 측정해야 한다. 손규칙 결합은 제거
//! 실험 재현용으로 테스트 전용 레거시(`combined_from_signals_legacy`)에만
//! 남겼다. general 폴백 게이트(신호 없음 판정)만 기존 규칙을
//! 유지한다: 개발셋에 general 문항이 없어 학습할 수 없다.
//!
//! 홀드아웃6은 0.5.0 손규칙 결합으로 Top1 49/60(81.7%)·
//! Top3 57/60(95.0%)를 측정해 합격선(90%·97%) 미달 뒤
//! 개발셋으로 강등됐다. 임베딩 신호 완전 제거 시 47/60·55/60
//! (가중치만 0이면 해제·폴백 참조가 남아 49/60 유지, 제거
//! 실험 하네스 `ablation_embed_removed_holdout6`). 다음 합격
//! 판정은 통합 뒤 독립 작성하는 새 홀드아웃으로 한다.
//!
//! 인접 분야 쌍 구분 신호(`pair_adjustments`, 0.3.2)는 일반
//! 언어 신호만 쓴다 — 돈 신호가 없으면 가격으로 보지 않고
//! 제도·발표·출처 신호면 사실 조사, 회의 신호가 없으면 문서
//! 요약, 고장 증상+대상(앱·화면·파일)이면 버그 수정, 왜·원리
//! 질문에 증상이 없으면 지식 질문, 맞춤법·다듬기 신호에
//! 증상이 없으면 다듬기·교정, 숫자와 연산 신호가 함께면
//! 수학·계산으로 기울인다. 가감값은 이제 결합 점수에 직접
//! 더하지 않고 헤드 특징(pair_pos/pair_neg)으로 들어간다.

use crate::types::ClassifyResult;

pub struct Field {
    pub code: &'static str,
    pub label: &'static str,
    pub keywords: &'static [&'static str],
}

pub const FIELDS: &[Field] = &[
    Field {
        code: "game:art-prompt",
        label: "이미지·3D 프롬프트",
        keywords: &[
            "프롬프트 만들",
            "이미지 프롬프트",
            "그림체",
            "3d 프롬프트",
            "아트 프롬프트",
            "image prompt",
            "생성 프롬프트",
        ],
    },
    Field {
        code: "vision:image",
        label: "이미지 이해",
        keywords: &[
            "캡처 봐",
            "사진 봐",
            "이미지 봐",
            "그림 봐",
            "사진 설명",
            "이미지 설명",
            "screenshot",
            "이 사진",
            "이 이미지",
        ],
    },
    Field {
        code: "code:debug",
        label: "버그 수정",
        keywords: &[
            "에러",
            "오류",
            "버그",
            "크래시",
            "안 돼",
            "안돼",
            "실패해",
            "debug",
            "exception",
            "traceback",
            "고장",
            // 증상 표현(분야 단서 없이 증상만 말하는 경우)
            "안 움직여",
            "하얗게만",
            "하얀 화면",
            "사라져 있어",
            "사라졌",
            "저장했는데",
            "다시 켜면",
            "안 켜져",
            "먹통",
            "반응이 없",
            "작동 안",
            "동작 안",
            "실행 안 돼",
            "튕겨",
            "꺼져버려",
            "멈춰버려",
            "열리지 않",
            "뜨지 않",
            "깨져서",
            "겹쳐서",
            "안 보여",
            "종료돼",
            "멈춰요",
            "초기화돼",
            "잘려서",
        ],
    },
    Field {
        code: "code:review",
        label: "코드 검토",
        keywords: &[
            "코드 검토",
            "코드 리뷰",
            "리뷰해",
            "보안 검토",
            "code review",
            "문제점 검토",
        ],
    },
    Field {
        code: "code:explain",
        label: "코드 설명",
        keywords: &[
            "코드 설명",
            "함수 무슨",
            "이 코드 뭐",
            "explain code",
            "코드 동작",
            "소스 설명",
        ],
    },
    Field {
        code: "code:generate",
        label: "코드 생성",
        keywords: &[
            "코드",
            "코딩",
            "함수 만들",
            "스크립트",
            "gdscript",
            "godot",
            "python",
            "파이썬",
            "javascript",
            "자바스크립트",
            "rust",
            "러스트",
            "프로그래밍",
            "구현해",
            "앱 만들",
            "프로그램 만들",
            // 웹·UI 동작 의도(만들어줘 단독으로는 분야를 정하지 않는다)
            "css",
            "html",
            "웹페이지",
            "짜줘",
            "프로그램 짜",
            "코드 짜",
            "버튼 누르면",
            "클릭하면",
            "마우스 올리면",
            "알림 울리게",
            "기능 만들",
            "앱으로 만들",
        ],
    },
    Field {
        code: "writing:devlog",
        label: "개발일지",
        keywords: &["개발일지", "개발 일지", "쇼츠 대본", "devlog"],
    },
    Field {
        code: "writing:blog",
        label: "블로그 글",
        keywords: &[
            "블로그",
            "게시글",
            "포스팅",
            "글 제목",
            "제목 5개",
            "제목 추천",
            "후기",
            "글 써줘",
            "포스팅해",
            "글 올려줘",
        ],
    },
    Field {
        code: "summary:meeting",
        label: "회의·대화 정리",
        // 정의 통일: 회의뿐 아니라 대화·통화·상담·채팅 같은
        // 사람 사이 대화 기록의 정리도 이 분야다. 맨 낱말
        // ("대화" 등)은 일반 대화·창작과 겹치므로 구절로 둔다.
        keywords: &[
            "회의",
            "결정 사항",
            "회의록",
            "미팅",
            "회의 내용",
            "회의 정리",
            "논의 내용",
            "회의에서 정한",
            "대화 내용",
            "대화 정리",
            "대화 요약",
            "통화 내용",
            "통화 정리",
            "통화 요약",
            "상담 내용",
            "상담 정리",
            "상담 요약",
            "카톡 대화",
            "카톡 내용",
            "채팅 내용",
            "채팅 정리",
            "메신저 대화",
            "문자 내용",
            "녹취 정리",
            "인터뷰 정리",
            "통화 녹음",
            "녹음 요약",
            "녹음 정리",
            "상담 기록",
            "대화 기록",
            "채팅 기록",
            "통화 기록",
        ],
    },
    Field {
        code: "summary:doc",
        label: "문서 요약",
        // "정리"는 짧게 둔다: 길이 가중에서 일반 동사가 분야 명사
        // (블로그·회의·표 등)를 이기지 않게 하기 위함이다.
        keywords: &[
            "요약",
            "핵심만",
            "줄여줘",
            "summary",
            "정리",
            "줄여서",
            "줄로 줄여",
            "결론만",
            "요점만",
            "간추려",
            "한 문단으로",
            "전문을",
            "기사 핵심",
            "보고서 핵심",
            "추려줘",
            "압축해",
        ],
    },
    Field {
        code: "research:price",
        label: "가격·한도 확인",
        keywords: &[
            "가격",
            "한도 얼마",
            "요금",
            "무료 한도",
            "얼마야",
            "비용 얼마",
            "구독료",
            "월 얼마",
            "정가",
            "결제 금액",
            "토큰당",
        ],
    },
    Field {
        code: "research:compare",
        label: "비교·추천",
        keywords: &["비교", "뭐가 좋", "어느 게", "추천", "차이점", " vs "],
    },
    Field {
        code: "research:fact",
        label: "사실 조사",
        keywords: &[
            "조사",
            "찾아",
            "출처",
            "최신",
            "사실 확인",
            "근거",
            "연구 결과",
            "얼마까지",
            "받을 수 있",
            "올해 기준",
            "현재 기준",
            "과학적으로",
            "사실이야",
            "진짜인지",
            "확정됐",
            "발표",
            "시행",
            "제도",
            "정책",
            "운영시간",
            "휴관",
            "정해졌",
            "권장량",
            "언제부터",
        ],
    },
    Field {
        code: "data:table",
        label: "표·데이터 처리",
        keywords: &[
            "표로 정리",
            "표 정리",
            "csv",
            "데이터",
            "엑셀",
            "스프레드시트",
            "표 만들",
            // 긴 구절을 겹쳐 두면 길이 가중으로 "정리" 같은
            // 일반 동사보다 구체적인 표 의도가 우선한다.
            "표로 정리해",
            "표로 만들어",
            "표 형태",
            "시트에서",
            "중복된 행",
            "중복 제거",
            "행과 열",
            "열로 나눠",
            "명단",
            "항목별",
            "순으로 정렬",
        ],
    },
    Field {
        code: "math",
        label: "수학·계산",
        keywords: &[
            "계산",
            "수학",
            "확률",
            "통계",
            "공식",
            "퍼센트",
            "방정식",
            "넓이",
            "둘레",
            "부피",
            "반지름",
            "지름",
            "각도",
            "평균 구",
            "값 구해",
            "곱하면",
            "나누면",
            "합이 얼마",
            "이자",
            "할인율",
            "중앙값",
        ],
    },
    Field {
        code: "translate",
        label: "번역",
        keywords: &[
            "번역",
            "영어로",
            "한국어로",
            "일본어로",
            "translate",
            "영문으로",
            "말로 바꿔",
            "표현으로 바꿔",
            "일본말로",
            "영어로는",
            "일본어로는",
            "중국어로",
            "중국말로",
            "프랑스어로",
            "스페인어로",
            "독일어로",
            "어떻게 말해",
            "뭐라고 말해",
        ],
    },
    Field {
        code: "game:content",
        label: "게임 콘텐츠",
        keywords: &[
            "퀘스트 대사",
            "아이템 이름",
            "npc 대사",
            "캐릭터 이름",
            "대사 만들",
            "이름 지어",
        ],
    },
    Field {
        code: "game:design",
        label: "게임 기획",
        keywords: &[
            "게임 기획",
            "밸런스",
            "성장 시스템",
            "레벨 디자인",
            "게임 설계",
            "게임",
            "레벨",
            "난이도",
            "성장 곡선",
            "재미 요소",
            "rpg",
        ],
    },
    Field {
        code: "writing:edit",
        label: "다듬기·교정",
        keywords: &[
            "교정",
            "다듬어",
            "자연스럽게 고쳐",
            "문장 다듬",
            "맞춤법",
            "띄어쓰기",
            "어색한 표현",
            "말투로 고쳐",
            "문장을 고쳐",
        ],
    },
    Field {
        code: "creative:story",
        label: "창작·이야기",
        keywords: &[
            "이야기",
            "소설",
            "무협 설정",
            "스토리",
            "창작",
            "시 써",
            "장면 써줘",
            "장면 묘사",
            "단편",
        ],
    },
    Field {
        code: "plan:multi",
        label: "다단계 계획",
        keywords: &[
            "로드맵",
            "계획 세워",
            "순서 정해",
            "단계별",
            "일정 짜",
            "뭐부터",
            "준비 과정",
            "과정 짜",
            "계획 짜",
            "공부 계획",
            "준비 순서",
            "일정표",
        ],
    },
    Field {
        code: "qa:quick",
        label: "빠른 단답",
        // 정의 통일: 빠른 단답은 (1) 짧게 답하라는 형식 표지가
        // 있는 질문과 (2) 현재 상태 한 가지를 묻는 짧은 실시간
        // 사실 질문(날씨·시각·환율·공휴일 등)을 모두 포함한다.
        // 실시간 주제 낱말만으로는 긴 분석·작성 요청까지 끌려
        // 오지 않게 짧게 두고, 길이·의도 게이트는 쌍 규칙
        // (pair_adjustments의 qa:quick 규칙)이 맡는다.
        keywords: &[
            "한 줄로",
            "짧게 답",
            "간단히 답",
            "단답",
            "한 단어로",
            "짧게 알려",
            "간단히 알려",
            "빠르게 답",
            "날씨",
            "기온",
            "미세먼지",
            "환율",
            "공휴일",
            "몇 시",
            "현재 시간",
            "지금 시간",
            "주가",
            "오늘 날짜",
            "무슨 요일",
            "일출",
            "일몰",
            "습도",
            "풍속",
            "교통 상황",
            // 실시간 주제를 묻는 일반 질문 구절(긴 구절이 짧은
            // 주제 낱말보다 길이 가중에서 앞선다).
            "날씨 어때",
            "기온 몇",
            "미세먼지 수치",
            "환율 알려",
            "환율 얼마",
            "공휴일이야",
            "몇 시야",
            "주가 얼마",
            "교통 상황 어때",
        ],
    },
    Field {
        code: "qa:knowledge",
        label: "지식 질문",
        keywords: &[
            "뭐야",
            "왜 그래",
            "개념",
            "설명해",
            "이유 알려",
            "생기는 거야",
            "왜 그런",
            "원리",
            "뜻이 뭐",
            "의미가 뭐",
            "어떻게 되는 거야",
            "왜 그런지",
            "이유가 뭐",
            "어떻게 작동",
            "왜 생기는",
        ],
    },
    Field {
        code: "general",
        label: "일반 대화",
        keywords: &[],
    },
];

pub const TAGS: &[&str] = &["long", "private", "urgent", "tool", "korean"];

pub fn is_valid_code(code: &str) -> bool {
    FIELDS.iter().any(|f| f.code == code)
}

pub fn label_of(code: &str) -> &'static str {
    FIELDS
        .iter()
        .find(|f| f.code == code)
        .map(|f| f.label)
        .unwrap_or("일반 대화")
}

fn detect_tags(prompt: &str, lower: &str, code: &str) -> Vec<String> {
    let mut tags = Vec::new();
    if prompt.chars().count() >= 4000 {
        tags.push("long".to_string());
    }
    const PRIVATE: &[&str] = &[
        "개인정보",
        "비밀번호",
        "주민등록",
        "미출시",
        "비밀",
        "기밀",
        "카드번호",
        "계좌",
    ];
    if PRIVATE.iter().any(|w| lower.contains(w)) {
        tags.push("private".to_string());
    }
    const URGENT: &[&str] = &["빨리", "긴급", "급해", "급합니다", "한 줄로"];
    if URGENT.iter().any(|w| lower.contains(w)) {
        tags.push("urgent".to_string());
    }
    const TOOL: &[&str] = &[
        "파일 실행",
        "명령 실행",
        "터미널에서",
        "폴더에서 실행",
        "스크립트 실행",
        "파일을 열어",
        "파일 읽어",
    ];
    if TOOL.iter().any(|w| lower.contains(w)) {
        tags.push("tool".to_string());
    }
    let korean_quality = ["한국어", "한글", "말투", "자연스럽게"]
        .iter()
        .any(|w| lower.contains(w));
    let writing_field = matches!(
        code,
        "writing:blog" | "writing:devlog" | "writing:edit" | "creative:story" | "game:content"
    );
    let has_hangul = prompt
        .chars()
        .any(|c| ('\u{ac00}'..='\u{d7a3}').contains(&c));
    if korean_quality || (writing_field && has_hangul) {
        tags.push("korean".to_string());
    }
    tags
}

/// 강한 키워드 신호 기준: 1층 1위 점수와 2위와의 차이.
const STRONG_KW_SCORE: i64 = 6;
const STRONG_KW_MARGIN: i64 = 2;
/// 결합 점수에서 키워드 점수를 눌러 담는 분모(점수/(점수+14)).
const KW_DENOMINATOR: f64 = 14.0;
/// 레거시 손규칙 결합 파라미터(테스트 전용). 실사용 결합은
/// 학습 헤드(HEAD_WEIGHTS)이며, 이 구조체는 제거 실험과
/// eval.rs `tune_grid` 재현용으로만 남겼다. 0.5.0 동결값은
/// 개발셋(개발 120 + 홀드아웃1~4 강등셋 240문항) 격자 탐색
/// 고원(proto 1.2~2.2 × embed 4~6 × unlock 0.03~0.05,
/// Top1 340~341/360·Top3 353~354/360)의 중심값이었다.
#[cfg(test)]
#[derive(Clone, Copy, Debug)]
pub(crate) struct CombineParams {
    pub proto_weight: f64,
    pub embed_weight: f64,
    pub unlock_margin: f64,
    pub min_embed_cosine: f64,
}

/// 레거시 동결값(2026-12-17). min_embed 0.70은 트랜스포머
/// 코사인 기저값 실측(일반 입력 0.84~0.97)을 보고 정했다.
#[cfg(test)]
pub(crate) const DEFAULT_PARAMS: CombineParams = CombineParams {
    proto_weight: 1.6,
    embed_weight: 5.0,
    unlock_margin: 0.04,
    min_embed_cosine: 0.70,
};
/// 3층 구제를 적용하는 최소 입력 길이(문자 수). "고마워" 같은
/// 짧은 인사·요청 단독은 임베딩 유사도가 높아도 general로 둔다
/// (기존 폴백 동작 유지). 개발셋 문항은 전부 13자 이상이라
/// 개발셋 수치에는 영향이 없다.
const MIN_EMBED_RESCUE_CHARS: usize = 8;
/// 키워드가 없을 때 분야로 인정하는 최소 코사인 유사도.
/// 0.3.2 문장 최대값 결합 뒤 짧은 일반 요청("알려줘" 0.19)이
/// 분야로 새지 않게 0.14에서 0.20으로 올렸다(실측).
/// 프로토타입 762문장 증강 뒤에는 분야 합본이 커져 코사인
/// 절대값이 희석돼(키워드 없는 증상 문장이 0.12~0.20 구간에
/// 몰림) 0.12로 재조정했다. 0.08에서는 "알려줘"가 분야로
/// 새는 것을 단위시험으로 확인했고, 0.12에서는 새지 않으며
/// LOO Top1 742→748/762·Top3 749→756/762로 올랐다(실측).
/// 이보다 낮으면 신호 없음으로 보고 general로 둔다.
const MIN_PROTO_COSINE: f64 = 0.12;
/// general 폴백 게이트에서 분야로 인정하는 최소 임베딩 코사인.
/// 트랜스포머 코사인 기저값(일반 입력 0.84~0.97)보다 낮게 둬
/// 모델이 있을 때의 구제만 허용한다(구 손규칙 min_embed).
const MIN_EMBED_COSINE: f64 = 0.70;
/// general 폴백 게이트의 프로브 구제 최소 마진(프로브 1위와
/// 2위 점수 차이). 프로브 1위가 결합 1위와 같고 마진이 이
/// 값 이상이며 입력이 8자 이상이면, 키워드·프로토타입 신호가
/// 약해도 분야로 인정한다. 프로브 도입 뒤 게이트가 프로브
/// 근거를 보지 못해 강등 세트 실경로 Top3가 헤드 적합보다
/// 12문항 낮아진 것을 확인해 추가했다(반복 CV 실경로 평균
/// Top1 656.3→660.5/712·Top3 698.5→702.8/712).
const MIN_PROBE_RESCUE_MARGIN: f64 = 0.05;

/// 인접 분야 쌍 구분 신호(0.3.2). 일반 언어 신호만으로 분야별
/// 가감값을 만든다. 반환은 (분야 코드, 가감값, 근거 문구).
/// 가감값은 결합 점수에 직접 더하지 않고 학습 헤드 특징
/// (pair_pos/pair_neg)으로 들어간다.
fn pair_adjustments(prompt: &str) -> Vec<(&'static str, f64, &'static str)> {
    let lower = prompt.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| lower.contains(w));
    let mut out: Vec<(&'static str, f64, &'static str)> = Vec::new();
    let mut push = |code, delta, why| out.push((code, delta, why));

    // research:fact ↔ research:price — 돈 신호 유무가 가른다.
    let money = has(&[
        "가격",
        "요금",
        "구독료",
        "결제",
        "할인",
        "정가",
        "유료",
        "무료 한도",
        "얼마 내",
        "비용",
        "토큰당",
        "월 얼마",
        "돈이 얼마",
    ]);
    let fact_signal = has(&[
        "제도",
        "정책",
        "확정",
        "발표",
        "시행",
        "적용",
        "기준",
        "운영시간",
        "휴관",
        "개통",
        "출처",
        "근거",
        "연구 결과",
        "통계",
        "사실 확인",
        "최신",
        "올해",
        "내년",
        "정해졌",
        "받을 수 있",
        "권장량",
        "언제부터",
        "바뀌었는지",
        "조사",
    ]);
    if money && !fact_signal {
        push("research:price", 0.35, "구분 규칙: 돈 신호");
    }
    if fact_signal && !money {
        push(
            "research:fact",
            0.40,
            "구분 규칙: 제도·발표·출처 신호, 돈 신호 없음",
        );
        push("research:price", -0.25, "구분 규칙: 돈 신호 없음");
    }

    // summary:doc ↔ summary:meeting — 회의·대화 신호 유무가
    // 가른다. 정의(회의·대화 정리)대로 대화·통화·상담·카톡·
    // 채팅 같은 대화 기록 신호도 회의 신호와 같은 급으로 본다.
    // 요약 의도가 함께 있을 때만 발동하므로 맨 낱말로 둔다.
    let meeting_signal = has(&[
        "회의",
        "미팅",
        "회의록",
        "논의",
        "안건",
        "참석자",
        "결정 사항",
        "담당자",
        "대화",
        "통화",
        "상담",
        "카톡",
        "채팅",
        "메신저",
        "녹취",
        "인터뷰",
        "문자 내용",
        "문자 대화",
    ]);
    let doc_object = has(&[
        "문서",
        "기사",
        "보고서",
        "계약서",
        "공지",
        "설명서",
        "논문",
        "자료",
        "전문",
        "사설",
        "칼럼",
        "인터뷰",
        "녹취록",
        "안내문",
        "책자",
        "긴 글",
        "이 글",
        "아래 글",
    ]);
    let summary_intent = has(&[
        "요약",
        "줄여",
        "핵심",
        "요점",
        "간추",
        "추려",
        "압축",
        "정리",
        "결론만",
    ]);
    if summary_intent && meeting_signal {
        push("summary:meeting", 0.40, "구분 규칙: 회의 신호");
        push("summary:doc", -0.15, "구분 규칙: 회의 신호 있음");
    }
    if summary_intent && doc_object && !meeting_signal {
        push("summary:doc", 0.40, "구분 규칙: 문서 대상, 회의 신호 없음");
        push("summary:meeting", -0.25, "구분 규칙: 회의 신호 없음");
    }

    // code:debug ↔ qa:knowledge / writing:edit — 고장 증상 유무.
    let symptom = has(&[
        "안 돼",
        "안돼",
        "멈춰",
        "꺼져",
        "깨져",
        "겹쳐",
        "사라",
        "안 보여",
        "안 열리",
        "안 움직",
        "먹통",
        "튕겨",
        "종료돼",
        "오류",
        "에러",
        "크래시",
        "버그",
        "고장",
        "반응이 없",
        "초기화돼",
        "잘려",
        "통과해버",
        "떨어져버",
        "하얗게",
        "하얀 화면",
        "실패해",
        "안 켜져",
        "느려지",
        "exception",
        "traceback",
        "error",
        "crash",
    ]);
    let artifact = has(&[
        "앱",
        "프로그램",
        "게임",
        "화면",
        "파일",
        "버튼",
        "실행",
        "저장",
        "로그인",
        "목록",
        "입력창",
        "사진",
        "소리",
        "캐릭터",
        "코드",
        "웹페이지",
    ]);
    if symptom && artifact {
        push("code:debug", 0.45, "구분 규칙: 고장 증상+대상");
        push("qa:knowledge", -0.20, "구분 규칙: 고장 증상 있음");
        push("writing:edit", -0.20, "구분 규칙: 고장 증상 있음");
    }
    let why_question = has(&[
        "왜 ",
        "왜?",
        "원리",
        "이유",
        "어떻게 생기",
        "뜻이 뭐",
        "개념",
        "어떻게 작동",
        "왜 그런",
        "왜 생기",
    ]);
    if why_question && !symptom && !fact_signal {
        push("qa:knowledge", 0.35, "구분 규칙: 왜·원리 질문, 증상 없음");
        push("code:debug", -0.20, "구분 규칙: 고장 증상 없음");
    }
    let edit_signal = has(&[
        "맞춤법",
        "띄어쓰기",
        "다듬",
        "교정",
        "어색한 표현",
        "말투로 고쳐",
        "문장을 고쳐",
        "자연스럽게 고쳐",
        "문장 다듬",
    ]);
    if edit_signal && !symptom {
        push("writing:edit", 0.40, "구분 규칙: 다듬기 신호, 증상 없음");
        push("code:debug", -0.20, "구분 규칙: 고장 증상 없음");
    }

    // code:explain ↔ qa:knowledge — 코드 대상 유무가 가른다(0.5.3).
    // 왜·원리·설명 의도라도 함수·코드 같은 대상이 있으면 코드
    // 설명이고, 대상이 없으면 일반 지식 질문이다.
    let code_artifact = has(&[
        "함수",
        "코드",
        "소스",
        "클래스",
        "변수",
        "반복문",
        "조건문",
        "정규식",
        "스크립트",
        "알고리즘",
        "설정값",
        "설정 파일",
        "쿼리",
        "메서드",
    ]);
    let explain_intent = has(&[
        "설명",
        "무슨 일",
        "뭐하는",
        "뭘 하는",
        "어떻게 동작",
        "왜 이렇게",
        "흐름",
        "원리",
        "이해하고",
        "궁금해",
        "뜻이 뭐",
        "어떤 순서",
        "어떻게 바뀌",
    ]);
    let create_intent = has(&[
        "만들어",
        "만들 수",
        "짜줘",
        "작성해",
        "구현해",
        "생성해줘",
        "코드로 짜",
    ]);
    let review_intent = has(&[
        "검토",
        "리뷰",
        "지적",
        "점검",
        "평가해",
        "살펴봐",
        "고칠 점",
        "문제점",
        "보안상",
        "위험한 부분",
        "훑어봐",
        "훑어줘",
    ]);
    if code_artifact && explain_intent && !symptom && !create_intent && !review_intent {
        push("code:explain", 0.40, "구분 규칙: 코드 대상+설명 의도");
        push("qa:knowledge", -0.25, "구분 규칙: 코드 대상 있음");
    }

    // code:generate ↔ code:review — 만들 의도 vs 살펴볼 의도(0.5.3).
    if code_artifact && review_intent && !create_intent {
        push("code:review", 0.40, "구분 규칙: 코드 대상+검토 의도");
        push("code:generate", -0.25, "구분 규칙: 만들 의도 없음");
    }
    if code_artifact && create_intent && !review_intent && !symptom {
        push("code:generate", 0.35, "구분 규칙: 코드 대상+만들 의도");
        push("code:review", -0.20, "구분 규칙: 검토 의도 없음");
        push("code:explain", -0.15, "구분 규칙: 만들 의도 있음");
    }

    // research:price ↔ research:compare/fact — 비교 의도와
    // 제도·발표 신호가 돈 신호보다 앞선다(0.5.3).
    let compare_signal = has(&[
        "비교",
        "차이점",
        "어느 게",
        "어느 쪽",
        "뭐가 더",
        "뭐가 좋",
        "장단점",
        " vs ",
        "유리해",
        "골라줘",
    ]);
    if compare_signal && money {
        push("research:compare", 0.40, "구분 규칙: 돈 신호+비교 의도");
        push("research:price", -0.25, "구분 규칙: 비교 의도 있음");
    } else if compare_signal {
        push("research:compare", 0.30, "구분 규칙: 비교 의도");
    }
    let fact_strong = has(&[
        "확정",
        "발표",
        "시행",
        "제도",
        "정책",
        "언제부터",
        "적용되는지",
        "바뀌었는지",
        "인상",
        "올랐는지",
    ]);
    if fact_strong && money && !has(&["얼마"]) {
        push(
            "research:fact",
            0.35,
            "구분 규칙: 제도·발표 신호, 금액 질문 없음",
        );
        push("research:price", -0.20, "구분 규칙: 금액 질문 없음");
    }

    // vision:image ↔ game:art-prompt — 이미 있는 이미지(첨부·
    // 캡처)를 보는 것과 새로 뽑을 지시문을 쓰는 것을 가른다(0.5.3).
    let attached_image = has(&[
        "첨부",
        "캡처",
        "스크린샷",
        "screenshot",
        "이 사진",
        "이 이미지",
        "이 그림",
        "사진 속",
        "이미지 속",
        "그림 속",
        "화면에 보이는",
        "적혀 있",
        "찍어 올렸",
    ]);
    let image_gen_intent = has(&[
        "프롬프트",
        "생성 지시문",
        "뽑을",
        "뽑는",
        "뽑아",
        "그림체",
        "일러스트를",
        "이미지를 생성",
        "그림을 생성",
        "지시문",
    ]);
    if attached_image && !image_gen_intent {
        push("vision:image", 0.40, "구분 규칙: 첨부·캡처 이미지");
        push("game:art-prompt", -0.25, "구분 규칙: 생성 의도 없음");
    }
    if image_gen_intent && !attached_image {
        push(
            "game:art-prompt",
            0.40,
            "구분 규칙: 이미지 생성 지시문 의도",
        );
        push("vision:image", -0.25, "구분 규칙: 첨부 이미지 없음");
    }

    // data:table ↔ summary:doc/math — 표 대상+처리 의도가
    // 가른다. "표" 맨 낱말은 표현·발표와 겹치므로 구절로 둔다.
    let table_object = has(&[
        "표로",
        "표에",
        "표 형태",
        "시트",
        "엑셀",
        "csv",
        "스프레드시트",
        "명단",
        "행과 열",
        "열로",
        "데이터",
    ]);
    let table_intent = has(&[
        "정리",
        "제거",
        "정렬",
        "나눠",
        "합계",
        "중복",
        "추려",
        "세어",
        "합쳐",
        "바꿔",
    ]);
    if table_object && table_intent {
        push("data:table", 0.40, "구분 규칙: 표 대상+처리 의도");
        push("summary:doc", -0.15, "구분 규칙: 표 처리 의도 있음");
        push("math", -0.15, "구분 규칙: 표 처리 의도 있음");
    }

    // math ↔ research:fact/qa:knowledge — 숫자+연산 신호.
    let has_digit = prompt.chars().any(|c| c.is_ascii_digit());
    let math_signal = has(&[
        "계산",
        "구해",
        "퍼센트",
        "%",
        "확률",
        "넓이",
        "둘레",
        "평균",
        "합이",
        "곱하",
        "나누",
        "더하",
        "빼면",
        "이자",
        "할인율",
        "속도",
        "거리",
        "방정식",
        "중앙값",
        "부피",
        "각도",
    ]);
    if has_digit && math_signal && !fact_signal {
        push("math", 0.40, "구분 규칙: 숫자+연산 신호");
    }

    // qa:quick ↔ research:fact/price·math — 짧은 실시간 사실
    // 질문은 빠른 단답이다(정의 통일). 현재 상태를 묻는 주제
    // 낱말이 있고 입력이 짧으며, 분석·작성·비교 같은 긴 작업
    // 의도가 없을 때만 발동한다. 같은 주제라도 원인 분석이나
    // 조사·비교를 시키면 사실 조사 쪽에 남는다. 가산값을 다른
    // 쌍 규칙(0.3~0.45)보다 크게 둔 것은, 일상 표현이라
    // 프로토타입·임베딩이 general 쪽으로 강하게 끌리는 짧은
    // 실시간 질문을 정의대로 단답으로 확정하기 위함이다.
    let realtime_topic = has(&[
        "날씨",
        "기온",
        "미세먼지",
        "환율",
        "공휴일",
        "몇 시",
        "현재 시간",
        "지금 시간",
        "주가",
        "오늘 날짜",
        "무슨 요일",
        "일출",
        "일몰",
        "습도",
        "풍속",
        "교통 상황",
    ]);
    let long_task_intent = has(&[
        "원인",
        "분석",
        "비교",
        "조사",
        "설명",
        "왜 ",
        "만들어",
        "써줘",
        "정리해",
        "요약",
        "전망",
        "예측",
        "전략",
        "계획",
    ]);
    if realtime_topic && prompt.chars().count() <= 40 && !long_task_intent {
        push("qa:quick", 1.30, "구분 규칙: 짧은 실시간 사실 질문");
        push("research:fact", -0.15, "구분 규칙: 단답성 실시간 질문");
        push("research:price", -0.15, "구분 규칙: 단답성 실시간 질문");
        push("math", -0.15, "구분 규칙: 단답성 실시간 질문");
    }
    out
}

pub(crate) struct Combined {
    field: &'static Field,
    /// 결합 점수(순위 기준). 학습 헤드에서는 소프트맥스 확률,
    /// 레거시(테스트 전용)에서는 가중합이다.
    score: f64,
    /// 2층 코사인 유사도(근거 표시·폴백 판정용)
    cosine: f64,
    /// 3층 임베딩 코사인 유사도(근거 표시용)
    embed_cosine: f64,
    /// 인접 쌍 구분 규칙 양수 가산 합(폴백 판정용)
    pair_bonus: f64,
    evidence: Vec<String>,
}

/// 한 입력의 1·2·3층 신호 묶음. 결합 파라미터 탐색에서 신호를
/// 한 번만 계산해 재사용하려고 분리했다.
pub(crate) struct Signals {
    kw: Vec<(&'static Field, i64, Vec<String>)>,
    proto: std::collections::HashMap<&'static str, f64>,
    embed: std::collections::HashMap<&'static str, f64>,
    /// 선형 프로브 점수(분야 코드별). 가중치가 없으면 빈 맵이다.
    probe: std::collections::HashMap<&'static str, f64>,
    pairs: Vec<(&'static str, f64, &'static str)>,
    prompt_chars: usize,
}

pub(crate) fn signals(prompt: &str) -> Signals {
    let (embed, probe) = crate::embed::embedding_and_probe_scores(prompt);
    Signals {
        kw: ranked_fields(prompt),
        proto: crate::classify_proto::prototype_scores(prompt)
            .into_iter()
            .collect(),
        embed: embed.into_iter().collect(),
        probe: probe.into_iter().collect(),
        pairs: pair_adjustments(prompt),
        prompt_chars: prompt.chars().count(),
    }
}

/// LOO 측정용 신호: 프로토타입 예시문장 1개를 2·3층에서 뺀다.
/// 프로브는 프로토타입 전체로 학습돼 있어 자기 문장이 학습에
/// 들어간 셈이므로, LOO에서는 프로브 신호를 비워 보수적으로 잰다.
#[cfg(test)]
pub(crate) fn signals_excluding(prompt: &str, code: &str, sentence_index: usize) -> Signals {
    Signals {
        kw: ranked_fields(prompt),
        proto: crate::classify_proto::prototype_scores_excluding(
            prompt,
            Some((code, sentence_index)),
        )
        .into_iter()
        .collect(),
        embed: crate::embed::embedding_scores_excluding(prompt, Some((code, sentence_index)))
            .into_iter()
            .collect(),
        probe: std::collections::HashMap::new(),
        pairs: pair_adjustments(prompt),
        prompt_chars: prompt.chars().count(),
    }
}

/// 1층·2층·3층 결합 순위. general 폴백이면 빈 목록을 반환한다.
/// 동점은 FIELDS 배열 순서(구체적인 분야 우선)를 따른다.
fn combined_ranked(prompt: &str) -> Vec<Combined> {
    combined_from_signals(&signals(prompt))
}

/// 학습형 결합 헤드(2026-12-18, 지적3 대응). 손규칙 결합
/// (가중합+강한키워드 확정+해제)을 다항 로지스틱 회귀
/// (분야 24개 소프트맥스, 분야 공유 가중치 14개)로 교체했다.
/// 분야별 편향은 두지 않는다: 개발셋에 없는 12분야가 학습에서
/// 억눌리는 것을 막기 위함이다(분야별 편향을 시험했을 때 전체
/// CV는 올랐으나 24분야 균형 부분집합이 악화해 폐기했다).
///
/// 초기 학습 데이터는 개발셋 120문항뿐이었다. 개발셋은 키워드
/// 1위가 120/120이라 헤드가 키워드를 과신하게 되는 편향이
/// 지적돼(홀드아웃9 오답 분석), 홀드아웃9 측정 뒤 홀드아웃9를
/// 개발셋으로 강등하고 재학습 데이터를 개발셋+강등된
/// 홀드아웃1~9 전체 712문항으로 확장했다(2026-12-18). 같은
/// 시점에 qa:quick 정의(형식 표지+짧은 실시간 사실 질문)와
/// summary:meeting 신호(대화·통화·상담·카톡 등)를 일반 표현
/// 기준으로 통일했다. 학습 설정은 기존 그대로다: 신호 탈락
/// (키워드/프로토타입/임베딩 각각 제거, 임베딩 제거 시 프로브도
/// 함께 제거)·우연 키워드 주입·코사인 잡음 증강(문항당
/// 원본+증강 7부), Adam 2500회, L2 0.003(홀드아웃 결과로
/// 고르지 않았다). 임베딩 특징을 포함해 이 VM의 모델 자산으로
/// 학습했다.
/// 홀드아웃10 측정 미달 뒤(문항 미열람) 선형 프로브 특징을
/// 더했다. 프로브는 학습 겹 문항+프로토타입 762문장으로 겹
/// 안에서 다시 학습하는 조건으로 검증했고, 분야별 편향·
/// top-k 문장 코사인·소프트맥스 투표·일반 표현 증강 문장
/// 추가는 균형 부분집합 또는 전체 CV가 악화해 폐기했다.
/// 5겹 교차검증(층화, 증강·프로브 학습은 학습 겹 안에서만)과
/// 전체 적합 수치는 train_head 하네스 실측을 아래 HEAD_WEIGHTS
/// 주석에 적는다. 강등 세트 수치는 학습에 쓴 세트의 참고
/// 수치라 합격 판정이 아니며, 합격 판정은 새 홀드아웃이 필요하다.
/// 재현·재학습 하네스: `cargo test --release train_head -- --ignored
/// --nocapture` (아래 tests). 외부 API·새 의존성 없이 로컬
/// 상수 가중치만으로 추론한다.
#[cfg(test)]
const HEAD_L2: f64 = 0.003;
/// 헤드 특징 수. 0.5.3에 마진·층간합의 3개(embed_margin·
/// layer_agree·proto_embed_agree)를 더해 재학습했으나 개발셋
/// 5겹 CV 오염 합계가 592→591/600으로 악화해 폐기했다.
/// 2026-12-18에 선형 프로브 원점수(probe)를 14번째 특징으로
/// 더했다(상대 우위·1위 표지 형태는 균형 분야 부분집합에서
/// 악화해 원점수만 채택, train_head 하네스 주석 참조).
const HEAD_DIM: usize = 14;
#[cfg(test)]
const HEAD_FEATURE_NAMES: [&str; HEAD_DIM] = [
    "kw_norm",
    "kw_is_top",
    "strong_kw",
    "proto",
    "proto_rel",
    "embed_rel",
    "embed_is_top",
    "pair_pos",
    "pair_neg",
    "kw_rel",
    "proto_is_top",
    "embed_abs",
    "kw_log",
    "probe",
];
/// HEAD_FEATURE_NAMES 순서의 학습 가중치. train_head 하네스
/// 출력(개발셋+강등 홀드아웃1~9 전체 712문항+증강, Adam
/// 2500회, L2 0.003, 임베딩·프로브 특징 포함)을 그대로 옮겼다.
/// 하네스 실측(2026-12-18, 이 VM 모델 자산): 프로브 추가 전
/// 5겹 CV 청정 Top1 648/712·Top3 700/712, 오염 5종 합계
/// 3178/3560, 전체 적합 649/712·700/712였다. 프로브 추가 뒤
/// 5겹 CV 청정 Top1 660/712·Top3 705/712, 균형 부분집합
/// (홀드아웃8·9) Top1 156/172·Top3 171/172, 오염 5종 합계
/// 3251/3560, 전체 적합 Top1 680/712·Top3 710/712다.
/// 반복 층화 CV(4회) 평균도 Top1 648.5→660.8/712,
/// Top3 699.8→705.8/712, 균형 Top3 169.0→170.5/172로
/// 올랐고 균형 Top1은 155.8→156.3/172로 유지됐다(오프라인
/// 실험 실측). 강등 세트 수치라 합격 판정이 아니며 새
/// 홀드아웃 측정이 필요하다. 가중치를 손으로 고치지 말고
/// 하네스로 재학습한다(프로브 구간도 함께 재생성된다).
const HEAD_WEIGHTS: [f64; HEAD_DIM] = [
    0.607893, 0.656883, -0.481412, 1.264050, 2.990559, 1.661954, -0.019179, 1.867614, -0.223653,
    0.973656, 1.020553, 0.332391, 1.491520, 6.272727,
];

/// 분야 순서(FIELDS)대로 정렬한 원신호. 학습 증강이 신호를
/// 직접 변형할 수 있게 분리했다.
#[derive(Clone)]
struct RawSignals {
    kw: [f64; 24],
    proto: [f64; 24],
    embed: [Option<f64>; 24],
    probe: [Option<f64>; 24],
    pair_pos: [f64; 24],
    pair_neg: [f64; 24],
}

fn raw_signals(signals: &Signals) -> RawSignals {
    let mut raw = RawSignals {
        kw: [0.0; 24],
        proto: [0.0; 24],
        embed: [None; 24],
        probe: [None; 24],
        pair_pos: [0.0; 24],
        pair_neg: [0.0; 24],
    };
    for (index, field) in FIELDS.iter().enumerate() {
        if let Some((_, score, _)) = signals.kw.iter().find(|(f, _, _)| f.code == field.code) {
            raw.kw[index] = *score as f64;
        }
        raw.proto[index] = signals.proto.get(field.code).copied().unwrap_or(0.0);
        raw.embed[index] = signals.embed.get(field.code).copied();
        raw.probe[index] = signals.probe.get(field.code).copied();
    }
    for (code, delta, _) in &signals.pairs {
        if let Some(index) = FIELDS.iter().position(|f| f.code == *code) {
            if *delta > 0.0 {
                raw.pair_pos[index] += delta;
            } else {
                raw.pair_neg[index] += delta;
            }
        }
    }
    raw
}

/// 최댓값이 아닌 분야는 1위와의 차이, 1위는 2위와의 차이.
/// 상대 우위를 절대 코사인 기저값과 분리해 학습시키기 위함이다.
fn rel_to_best_other(values: &[f64; 24]) -> [f64; 24] {
    let mut sorted = *values;
    sorted.sort_by(|a, b| b.partial_cmp(a).unwrap_or(std::cmp::Ordering::Equal));
    let (top, second) = (sorted[0], sorted[1]);
    let mut out = [0.0; 24];
    for (index, value) in values.iter().enumerate() {
        out[index] = if *value == top {
            value - second
        } else {
            value - top
        };
    }
    out
}

/// 분야별 헤드 특징 13개(HEAD_FEATURE_NAMES 순서). 임베딩이
/// 없으면(모델 없음·손상) 임베딩 특징은 중립 0이라 나머지
/// 신호만으로 순위가 정해진다.
fn head_features(raw: &RawSignals) -> [[f64; HEAD_DIM]; 24] {
    let kw_norm: [f64; 24] = std::array::from_fn(|i| raw.kw[i] / (raw.kw[i] + KW_DENOMINATOR));
    let kw_rel = rel_to_best_other(&kw_norm);
    let proto_rel = rel_to_best_other(&raw.proto);
    let kw_top_index = (0..24)
        .max_by(|a, b| {
            raw.kw[*a]
                .partial_cmp(&raw.kw[*b])
                .unwrap_or(std::cmp::Ordering::Equal)
                .then(b.cmp(a))
        })
        .unwrap_or(0);
    let kw_second = (0..24)
        .filter(|i| *i != kw_top_index)
        .map(|i| raw.kw[i])
        .fold(0.0, f64::max);
    let strong = raw.kw[kw_top_index] >= STRONG_KW_SCORE as f64
        && raw.kw[kw_top_index] - kw_second >= STRONG_KW_MARGIN as f64;
    let kw_max = raw.kw[kw_top_index];
    let proto_max = raw.proto.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let embed_present: Vec<f64> = raw.embed.iter().filter_map(|v| *v).collect();
    let embed_mean = if embed_present.is_empty() {
        0.0
    } else {
        embed_present.iter().sum::<f64>() / embed_present.len() as f64
    };
    let embed_top_index = (0..24).filter(|i| raw.embed[*i].is_some()).max_by(|a, b| {
        raw.embed[*a]
            .unwrap_or(f64::NEG_INFINITY)
            .partial_cmp(&raw.embed[*b].unwrap_or(f64::NEG_INFINITY))
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(b.cmp(a))
    });
    std::array::from_fn(|i| {
        let (embed_rel, embed_abs) = match raw.embed[i] {
            Some(cosine) => ((cosine - embed_mean) * 10.0, (cosine - 0.85) * 2.0),
            None => (0.0, 0.0),
        };
        [
            kw_norm[i],
            if raw.kw[i] > 0.0 && raw.kw[i] == kw_max {
                1.0
            } else {
                0.0
            },
            if strong && i == kw_top_index {
                1.0
            } else {
                0.0
            },
            raw.proto[i],
            proto_rel[i] * 2.0,
            embed_rel,
            if embed_top_index == Some(i) { 1.0 } else { 0.0 },
            raw.pair_pos[i],
            raw.pair_neg[i],
            kw_rel[i],
            if raw.proto[i] == proto_max { 1.0 } else { 0.0 },
            embed_abs,
            (1.0 + raw.kw[i]).ln() / 3.0,
            // 프로브가 없으면(모델·가중치 없음) 중립 0이다.
            raw.probe[i].unwrap_or(0.0),
        ]
    })
}

fn head_logits(raw: &RawSignals, weights: &[f64; HEAD_DIM]) -> [f64; 24] {
    let features = head_features(raw);
    std::array::from_fn(|i| {
        features[i]
            .iter()
            .zip(weights.iter())
            .map(|(feature, weight)| feature * weight)
            .sum()
    })
}

/// 학습 헤드 결합 순위(실사용 경로). 점수는 24분야 소프트맥스
/// 확률이다. 신호가 있는 분야만 후보로 두고, general 폴백
/// 게이트(신호 없음 판정)는 기존 규칙을 유지한다. 개발셋에
/// general 문항이 없어 폴백 임계값은 학습 대상이 아니다.
pub(crate) fn combined_from_signals(signals: &Signals) -> Vec<Combined> {
    let raw = raw_signals(signals);
    let logits = head_logits(&raw, &HEAD_WEIGHTS);
    let max_logit = logits.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let exp_sum: f64 = logits.iter().map(|l| (l - max_logit).exp()).sum();
    let mut ranked: Vec<(usize, Combined)> = FIELDS
        .iter()
        .enumerate()
        .filter(|(index, _)| {
            raw.kw[*index] > 0.0
                || raw.proto[*index] > 0.0
                || raw.embed[*index].is_some()
                || raw.pair_pos[*index] > 0.0
        })
        .map(|(index, field)| {
            let mut evidence = signals
                .kw
                .iter()
                .find(|(f, _, _)| f.code == field.code)
                .map(|(_, _, e)| e.clone())
                .unwrap_or_default();
            for (code, delta, why) in &signals.pairs {
                if *code == field.code && *delta > 0.0 {
                    evidence.push(why.to_string());
                }
            }
            (
                index,
                Combined {
                    field,
                    score: (logits[index] - max_logit).exp() / exp_sum,
                    cosine: raw.proto[index],
                    embed_cosine: raw.embed[index].unwrap_or(0.0),
                    pair_bonus: raw.pair_pos[index],
                    evidence,
                },
            )
        })
        .collect();
    ranked.sort_by(|a, b| {
        b.1.score
            .partial_cmp(&a.1.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.cmp(&b.0))
    });
    let ranked: Vec<Combined> = ranked.into_iter().map(|(_, c)| c).collect();
    // 정의 확정 쌍 신호(pair_bonus 0.45 초과, 현재는 qa:quick
    // 짧은 실시간 사실 질문 규칙만 해당)가 있는 분야가 있으면
    // general은 후보에서 뺀다. 일상 표현이라 프로토타입·
    // 임베딩이 general 쪽으로 강하게 끌려도 분야 정의가
    // 우선해야 하기 때문이다. 일반 쌍 규칙 가산값은 최대
    // 0.45라 이 게이트에 걸리지 않는다.
    let ranked: Vec<Combined> = if ranked
        .iter()
        .any(|c| c.field.code != "general" && c.pair_bonus > 0.45)
    {
        ranked
            .into_iter()
            .filter(|c| c.field.code != "general")
            .collect()
    } else {
        ranked
    };
    // general 폴백 게이트: 키워드가 없고 프로토타입·구분 신호가
    // 약하면, 임베딩 1위가 결합 1위와 같고 충분히 높거나
    // 프로브 1위가 결합 1위와 같고 마진이 충분할 때만 분야로
    // 인정한다(짧은 일반 요청이 분야로 새는 것 방지).
    let (embed_top_code, embed_top) = signals
        .embed
        .iter()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(code, score)| (Some(*code), *score))
        .unwrap_or((None, f64::NEG_INFINITY));
    let mut probe_sorted: Vec<(&str, f64)> = signals
        .probe
        .iter()
        .map(|(code, score)| (*code, *score))
        .collect();
    probe_sorted.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    let probe_rescue = |top_code: &str| {
        signals.prompt_chars >= MIN_EMBED_RESCUE_CHARS
            && probe_sorted.first().is_some_and(|(code, _)| *code == top_code)
            && probe_sorted.len() >= 2
            && probe_sorted[0].1 - probe_sorted[1].1 >= MIN_PROBE_RESCUE_MARGIN
    };
    match ranked.first() {
        None => Vec::new(),
        Some(top) if top.field.code == "general" => Vec::new(),
        Some(top)
            if signals.kw.is_empty()
                && top.cosine < MIN_PROTO_COSINE
                && top.pair_bonus < 0.30
                && (embed_top < MIN_EMBED_COSINE
                    || embed_top_code != Some(top.field.code)
                    || signals.prompt_chars < MIN_EMBED_RESCUE_CHARS)
                && !probe_rescue(top.field.code) =>
        {
            Vec::new()
        }
        Some(_) => ranked,
    }
}

/// 레거시 손규칙 결합(테스트 전용, 제거 실험·격자 탐색 재현용).
/// 실사용 경로는 위 학습 헤드 `combined_from_signals`다.
#[cfg(test)]
pub(crate) fn combined_from_signals_legacy(
    signals: &Signals,
    params: &CombineParams,
) -> Vec<Combined> {
    let kw = &signals.kw;
    let proto = &signals.proto;
    let embed = &signals.embed;
    let (embed_top_code, embed_top) = embed
        .iter()
        .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(code, score)| (Some(*code), *score))
        .unwrap_or((None, f64::NEG_INFINITY));
    let mut combined: Vec<(usize, Combined)> = FIELDS
        .iter()
        .enumerate()
        .filter_map(|(index, field)| {
            let kw_entry = kw.iter().find(|(f, _, _)| f.code == field.code);
            let kw_score = kw_entry.map(|(_, s, _)| *s).unwrap_or(0);
            let cosine = proto.get(field.code).copied().unwrap_or(0.0);
            let embed_cosine = embed.get(field.code).copied().unwrap_or(0.0);
            if kw_score == 0 && cosine == 0.0 && embed_cosine <= 0.0 {
                return None;
            }
            let score = kw_score as f64 / (kw_score as f64 + KW_DENOMINATOR)
                + params.proto_weight * cosine
                + params.embed_weight * embed_cosine;
            Some((
                index,
                Combined {
                    field,
                    score,
                    cosine,
                    embed_cosine,
                    pair_bonus: 0.0,
                    evidence: kw_entry.map(|(_, _, e)| e.clone()).unwrap_or_default(),
                },
            ))
        })
        .collect();
    // 인접 분야 쌍 구분 규칙 가감. 후보가 없던 분야도 규칙
    // 신호만으로 후보에 들어올 수 있다(양수 가감일 때만).
    for (code, delta, why) in &signals.pairs {
        let (code, delta, why) = (*code, *delta, *why);
        if let Some((_, entry)) = combined.iter_mut().find(|(_, c)| c.field.code == code) {
            entry.score += delta;
            if delta > 0.0 {
                entry.pair_bonus += delta;
                entry.evidence.push(why.to_string());
            }
        } else if delta > 0.0 {
            if let Some((index, field)) = FIELDS.iter().enumerate().find(|(_, f)| f.code == code) {
                combined.push((
                    index,
                    Combined {
                        field,
                        score: delta
                            + params.embed_weight * embed.get(code).copied().unwrap_or(0.0),
                        cosine: 0.0,
                        embed_cosine: embed.get(code).copied().unwrap_or(0.0),
                        pair_bonus: delta,
                        evidence: vec![why.to_string()],
                    },
                ));
            }
        }
    }
    // 음수 조정으로 결합 점수가 0 이하가 된 분야는 후보에서
    // 제외한다(점수 없는 분야가 Top3에 남지 않게).
    combined.retain(|(_, c)| c.score > 0.0);
    combined.sort_by(|a, b| {
        b.1.score
            .partial_cmp(&a.1.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.0.cmp(&b.0))
    });
    let mut ranked: Vec<Combined> = combined.into_iter().map(|(_, c)| c).collect();

    // 규칙 1: 강한 키워드 신호면 1층 1위를 맨 앞으로 확정한다.
    // 단, 3층 임베딩 1위가 다른 분야이고 유사도 차이가 크면
    // 확정을 풀고 결합 점수 순위를 그대로 쓴다(0.4.0).
    if let Some((top_field, top_score, _)) = kw.first() {
        let second_score = kw.get(1).map(|(_, s, _)| *s).unwrap_or(0);
        if *top_score >= STRONG_KW_SCORE && top_score - second_score >= STRONG_KW_MARGIN {
            let embed_strong = embed.get(top_field.code).copied().unwrap_or(0.0);
            let unlocked = embed_top - embed_strong > params.unlock_margin;
            if !unlocked {
                if let Some(pos) = ranked.iter().position(|c| c.field.code == top_field.code) {
                    let winner = ranked.remove(pos);
                    ranked.insert(0, winner);
                }
                return ranked;
            }
        }
    }
    // 규칙 3: general 폴백은 신호가 정말 없을 때만.
    match ranked.first() {
        None => Vec::new(),
        Some(top) if top.field.code == "general" => Vec::new(),
        // 3층 구제는 임베딩 1위 분야가 결합 1위와 같을 때만 한다.
        // 임베딩 1위가 general인데 다른 분야가 결합 점수로 앞선
        // 짧은 일반 요청("그냥 만들어줘"·"알려줘")이 분야로 새는
        // 것을 막기 위함이다.
        Some(top)
            if kw.is_empty()
                && top.cosine < MIN_PROTO_COSINE
                && top.pair_bonus < 0.30
                && (embed_top < params.min_embed_cosine
                    || embed_top_code != Some(top.field.code)
                    || signals.prompt_chars < MIN_EMBED_RESCUE_CHARS) =>
        {
            Vec::new()
        }
        Some(_) => ranked,
    }
}

/// 분야별 결합 점수 내림차순(동점은 FIELDS 배열 순서). 점수는
/// 헤드 확률 × 1000을 반올림한 값(후보 최소 1)이다. 신호가
/// 없으면 `general` 하나만 둔다. eval.rs Top3는 이 순위를
/// 그대로 쓴다.
pub fn ranked(prompt: &str) -> Vec<(String, i64)> {
    let combined = combined_ranked(prompt);
    if combined.is_empty() {
        return vec![("general".to_string(), 0)];
    }
    combined
        .into_iter()
        .take(8)
        .map(|c| {
            (
                c.field.code.to_string(),
                ((c.score * 1000.0).round() as i64).max(1),
            )
        })
        .collect()
}

/// 레거시 파라미터 탐색용 순위 코드 목록(폴백이면 general 하나).
#[cfg(test)]
pub(crate) fn ranked_codes_from_signals(signals: &Signals, params: &CombineParams) -> Vec<String> {
    let combined = combined_from_signals_legacy(signals, params);
    if combined.is_empty() {
        return vec!["general".to_string()];
    }
    combined
        .into_iter()
        .take(8)
        .map(|c| c.field.code.to_string())
        .collect()
}

fn ranked_fields(prompt: &str) -> Vec<(&'static Field, i64, Vec<String>)> {
    let lower = prompt.to_lowercase();
    let mut scored: Vec<(usize, &'static Field, i64, Vec<String>)> = Vec::new();
    for (index, field) in FIELDS.iter().enumerate() {
        let matched: Vec<&str> = field
            .keywords
            .iter()
            .copied()
            .filter(|kw| lower.contains(kw))
            .collect();
        // 겹침 dedup(0.5.3): 다른 매치 키워드에 포함되는 짧은
        // 키워드는 같은 글자 구간을 이중·삼중으로 세지 않게 뺀다
        // (예: "표로 정리해"가 "표로 정리"까지 함께 세던 것).
        // 가장 긴 구절 하나만 남긴다.
        let kept: Vec<&str> = matched
            .iter()
            .copied()
            .filter(|kw| {
                !matched
                    .iter()
                    .any(|other| other.len() > kw.len() && other.contains(kw))
            })
            .collect();
        // 길이 가중: 긴/구체적인 구절이 짧은 일반 단어를 이긴다.
        let mut score: i64 = kept.iter().map(|kw| kw.chars().count() as i64).sum();
        let evidence: Vec<String> = kept.iter().map(|kw| (*kw).to_string()).collect();
        // 긴 입력은 요약 가능성을 조금 올린다(시제품 규칙 이식).
        if field.code == "summary:doc" && prompt.chars().count() > 1500 {
            score += 3;
        }
        if score > 0 {
            scored.push((index, field, score, evidence));
        }
    }
    scored.sort_by(|a, b| b.2.cmp(&a.2).then(a.0.cmp(&b.0)));
    scored
        .into_iter()
        .map(|(_, field, score, evidence)| (field, score, evidence))
        .collect()
}

pub fn classify(prompt: &str) -> ClassifyResult {
    let lower = prompt.to_lowercase();
    let ranked = combined_ranked(prompt);
    let (code, confidence, evidence) = match ranked.first() {
        None => ("general", 0.35, Vec::new()),
        Some(top) => {
            let second_score = ranked.get(1).map(|c| c.score).unwrap_or(0.0);
            let margin = if top.score > 0.0 {
                (top.score - second_score) / top.score
            } else {
                0.0
            };
            let conf = (0.55 + 0.4 * margin).min(0.95);
            let mut evidence = top.evidence.clone();
            if top.cosine >= 0.10 {
                evidence.push(format!("예시문장 유사도 {:.2}", top.cosine));
            }
            if top.embed_cosine >= 0.10 {
                evidence.push(format!("임베딩 유사도 {:.2}", top.embed_cosine));
            }
            (top.field.code, (conf * 100.0).round() / 100.0, evidence)
        }
    };
    ClassifyResult {
        code: code.to_string(),
        label: label_of(code).to_string(),
        confidence,
        tags: detect_tags(prompt, &lower, code),
        evidence,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn twenty_four_fields() {
        assert_eq!(FIELDS.len(), 24);
        let mut codes: Vec<&str> = FIELDS.iter().map(|f| f.code).collect();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 24);
    }

    #[test]
    fn classifies_nine_plus_fields() {
        let cases = [
            ("GDScript로 점프 함수 만들어줘", "code:generate"),
            ("이 에러 왜 나? 실행하면 크래시 나", "code:debug"),
            ("이 코드 문제점 검토해줘, 보안 검토도", "code:review"),
            ("집하 게임 밸런스 기획해줘", "game:design"),
            ("퀘스트 대사 5개 만들어줘", "game:content"),
            ("블로그 제목 5개 추천해줘", "writing:blog"),
            ("개발일지 다듬어줘", "writing:devlog"),
            ("Groq랑 Gemini 비교해줘, 뭐가 좋아?", "research:compare"),
            ("무료 한도 얼마야?", "research:price"),
            ("이 긴 글 핵심만 요약해줘", "summary:doc"),
            ("회의 결정 사항 정리해줘", "summary:meeting"),
            ("이 문장 영어로 번역해줘", "translate"),
            ("확률 계산해줘, 공식도 알려줘", "math"),
            ("이 데이터를 표로 정리해줘", "data:table"),
            ("로드맵 세워줘, 단계별 순서 정해줘", "plan:multi"),
            ("무협 이야기 설정 만들어줘, 소설처럼", "creative:story"),
            ("이 캡처 봐줘, 사진 설명해줘", "vision:image"),
            ("그림체 통일 프롬프트 만들어줘", "game:art-prompt"),
            ("안녕, 오늘 기분 어때?", "general"),
        ];
        for (prompt, expected) in cases {
            assert_eq!(classify(prompt).code, expected, "prompt={prompt}");
        }
    }

    #[test]
    fn tags_detected() {
        let long = "가".repeat(4001);
        assert!(classify(&long).tags.contains(&"long".to_string()));
        assert!(classify("비밀번호 같은 개인정보가 들어있어, 빨리 답해줘")
            .tags
            .contains(&"private".to_string()));
        assert!(classify("비밀번호 같은 개인정보가 들어있어, 빨리 답해줘")
            .tags
            .contains(&"urgent".to_string()));
        assert!(classify("터미널에서 명령 실행해줘")
            .tags
            .contains(&"tool".to_string()));
        assert!(classify("한국어 말투로 블로그 글 써줘")
            .tags
            .contains(&"korean".to_string()));
        for tag in classify("아무 질문").tags {
            assert!(TAGS.contains(&tag.as_str()));
        }
    }

    #[test]
    fn specific_phrase_beats_generic_verb() {
        // 길이 가중: 구체 구절(표로 정리해)이 일반 동사(정리)를 이긴다.
        assert_eq!(classify("명단을 표로 정리해줘").code, "data:table");
        assert_eq!(classify("회의 내용 정리해줘").code, "summary:meeting");
        assert_eq!(classify("블로그 글 정리해줘").code, "writing:blog");
        assert_eq!(classify("이 문서 정리해서 보여줘").code, "summary:doc");
    }

    #[test]
    fn intent_patterns_without_field_noun() {
        let cases = [
            ("버튼 누르면 소리 나게 만들어줘", "code:generate"),
            ("앱이 먹통이라 아무것도 안 움직여", "code:debug"),
            ("저장한 글이 다시 켜면 사라졌어", "code:debug"),
            ("여행 후기 글 써줘", "writing:blog"),
            ("수면과 기억에 대한 연구 결과 알려줘", "research:fact"),
            ("이 보고서 결론만 간추려줘", "summary:doc"),
            ("이 인사말 중국어로 어떻게 말해?", "translate"),
            ("삼각형 넓이 값 구해줘", "math"),
            ("시트에서 중복 제거하는 법 알려줘", "data:table"),
            ("시험 준비 뭐부터 하면 돼?", "plan:multi"),
            ("바다가 파란 이유 알려줘", "qa:knowledge"),
            ("노인이 강가에서 낚시하는 장면 써줘", "creative:story"),
            ("성장 곡선 밸런스 어떻게 잡아?", "game:design"),
        ];
        for (prompt, expected) in cases {
            assert_eq!(classify(prompt).code, expected, "prompt={prompt}");
        }
    }

    #[test]
    fn generic_request_verbs_alone_stay_general() {
        // 만들어줘/알려줘 단독으로는 특정 분야로 몰지 않는다.
        assert_eq!(classify("그냥 만들어줘").code, "general");
        assert_eq!(classify("알려줘").code, "general");
    }

    #[test]
    fn ranked_order_and_fallback() {
        assert_eq!(
            ranked("안녕, 오늘 기분 어때?"),
            vec![("general".to_string(), 0)]
        );
        let r = ranked("블로그 시작하려는데 단계별 계획 세워줘");
        assert_eq!(r.first().map(|(c, _)| c.as_str()), Some("plan:multi"));
        assert!(r.iter().any(|(c, _)| c == "writing:blog"), "{r:?}");
        assert_eq!(
            r.first().map(|(c, _)| c.as_str()),
            Some(
                classify("블로그 시작하려는데 단계별 계획 세워줘")
                    .code
                    .as_str()
            )
        );
    }

    #[test]
    fn evidence_and_confidence_present() {
        let r = classify("파이썬 스크립트 코드 만들어줘");
        assert_eq!(r.code, "code:generate");
        assert!(!r.evidence.is_empty());
        assert!(r.confidence > 0.5 && r.confidence <= 0.95);
    }
    #[test]
    fn proto_layer_rescues_no_keyword_prompts() {
        // 키워드가 없는 일상 표현은 2층이 구제한다.
        assert_eq!(
            classify("숫자 목록을 받아서 짝수만 골라 합을 구하는 함수를 만들어줘").code,
            "code:generate"
        );
        assert_eq!(
            classify("반복문이 끝나지 않고 계속 돌아서 컴퓨터가 뜨거워져요").code,
            "code:debug"
        );
        assert_eq!(
            classify("바닷물이 짠 이유를 쉽게 알려줘").code,
            "qa:knowledge"
        );
        assert_eq!(
            classify("말하는 고양이가 주인공인 짧은 동화를 지어줘").code,
            "creative:story"
        );
    }

    #[test]
    fn proto_layer_overrides_weak_incidental_keyword() {
        // 약한 우연 매치(데이터베이스 속 데이터, 한글 제목 속 글 제목)는
        // 2층이 뒤집을 수 있다.
        assert_eq!(
            classify("앱이 업데이트 뒤로 시작할 때 강제 종료돼요. 로그를 보면 데이터베이스 연결 부분에서 멈추는 것 같아요")
                .code,
            "code:debug"
        );
        assert_eq!(
            classify("파일을 저장하면 한글 제목이 물음표로 깨져서 나와요").code,
            "code:debug"
        );
    }

    #[test]
    fn strong_keyword_beats_proto_content_words() {
        // 강한 키워드 신호(일본어로 바꿔줘 류의 구체 구절 + 내용 단어
        // 회의)가 있어도 의도 분야가 유지된다.
        assert_eq!(
            classify("이 문장을 일본어로 번역해줘: 내일 회의는 오후 세 시로 미뤄졌습니다").code,
            "translate"
        );
        assert_eq!(classify("블로그 제목 5개 추천해줘").code, "writing:blog");
    }

    #[test]
    fn general_fallback_only_without_signal() {
        for prompt in ["음...", "배고파", "고마워", "그냥 만들어줘", "알려줘"] {
            assert_eq!(classify(prompt).code, "general", "prompt={prompt}");
            assert_eq!(ranked(prompt), vec![("general".to_string(), 0)]);
        }
    }

    #[test]
    fn pair_rules_disambiguate_adjacent_fields() {
        // 일반 언어 신호 기반 인접 쌍 구분(0.3.2).
        let cases = [
            // fact ↔ price: 돈 신호 없으면 사실 조사
            (
                "올해부터 시행되는 제도가 언제 적용되는지 확인해줘",
                "research:fact",
            ),
            (
                "이 구독 서비스 월 요금이 얼마인지 확인해줘",
                "research:price",
            ),
            // summary:doc ↔ meeting: 회의 신호 없으면 문서 요약
            ("첨부한 보고서 핵심만 추려서 요약해줘", "summary:doc"),
            ("회의에서 결정 사항만 추려서 정리해줘", "summary:meeting"),
            // debug ↔ qa: 증상+대상 vs 왜·원리
            ("앱 화면이 멈춰서 버튼을 눌러도 반응이 없어요", "code:debug"),
            ("하늘이 파랗게 보이는 원리를 설명해줘", "qa:knowledge"),
            // debug ↔ edit: 다듬기 신호, 증상 없음
            ("이 문장의 어색한 표현을 자연스럽게 고쳐줘", "writing:edit"),
            ("파일을 열면 글자가 겹쳐서 화면이 깨져 보여요", "code:debug"),
            // math: 숫자+연산
            (
                "원금 200만 원에 연 3% 이자가 붙으면 2년 뒤 얼마인지 계산해줘",
                "math",
            ),
        ];
        for (prompt, expected) in cases {
            assert_eq!(classify(prompt).code, expected, "prompt={prompt}");
        }
    }

    #[test]
    fn keyword_overlap_is_not_triple_counted() {
        // "표로 정리해"는 "표로 정리"를 포함하므로 긴 구절
        // 하나(6자)만 센다. 종전에는 5+6=11이었다.
        let fields = ranked_fields("명단을 표로 정리해줘");
        let table = fields
            .iter()
            .find(|(f, _, _)| f.code == "data:table")
            .expect("data:table 후보");
        assert_eq!(table.2, vec!["표로 정리해".to_string(), "명단".to_string()]);
        assert_eq!(table.1, 2 + 6);
        assert_eq!(classify("명단을 표로 정리해줘").code, "data:table");
    }

    #[test]
    fn pair_rules_cover_confusion_pairs() {
        // 0.5.3 혼동쌍 확장(일반 언어 신호만).
        let cases = [
            // explain ↔ qa:knowledge: 코드 대상 유무
            ("이 함수가 무슨 일을 하는지 설명해줘", "code:explain"),
            (
                "이 코드가 왜 이렇게 동작하는지 원리를 설명해줘",
                "code:explain",
            ),
            ("하늘이 파랗게 보이는 원리를 설명해줘", "qa:knowledge"),
            // generate ↔ review: 만들 의도 vs 검토 의도
            (
                "이 코드를 보고 보안상 위험한 부분을 지적해줘",
                "code:review",
            ),
            ("숫자를 세는 함수를 만들어줘", "code:generate"),
            // price ↔ compare/fact: 비교 의도·발표 신호
            (
                "두 요금제 중 어느 쪽이 더 유리한지 비교해줘",
                "research:compare",
            ),
            ("요금 인상이 확정됐는지 발표를 확인해줘", "research:fact"),
            (
                "이 구독 서비스 월 요금이 얼마인지 확인해줘",
                "research:price",
            ),
            // vision ↔ art-prompt: 첨부 이미지 vs 생성 지시문
            ("첨부한 사진 속 간판 글자를 읽어줘", "vision:image"),
            ("밤하늘 성을 뽑는 이미지 프롬프트를 써줘", "game:art-prompt"),
        ];
        for (prompt, expected) in cases {
            assert_eq!(classify(prompt).code, expected, "prompt={prompt}");
        }
    }

    #[test]
    fn quick_and_meeting_definitions_unified() {
        // qa:quick 정의 통일: 형식 표지가 없어도 짧은 실시간
        // 사실 질문은 빠른 단답이다. 같은 주제의 긴 분석 요청은
        // 빠른 단답으로 끌려가지 않는다.
        for prompt in [
            "부산 기온 몇 도야?",
            "오늘 미세먼지 수치 어때?",
            "엔화 환율 알려줘",
            "이번 주 토요일 공휴일인가?",
        ] {
            assert_eq!(classify(prompt).code, "qa:quick", "prompt={prompt}");
        }
        assert_ne!(
            classify("환율이 오르는 원인과 앞으로의 전망을 분석해줘").code,
            "qa:quick"
        );
        // summary:meeting 정의 통일: 회의뿐 아니라 대화·통화·
        // 상담·채팅 기록 정리도 회의·대화 정리다.
        for prompt in [
            "동료랑 나눈 채팅 내용에서 할 일만 정리해줘",
            "거래처 통화 녹음 요약해줘",
            "고객 상담 기록에서 약속한 것들만 추려줘",
            "카톡으로 나눈 대화 요약해줘",
        ] {
            assert_eq!(classify(prompt).code, "summary:meeting", "prompt={prompt}");
        }
        // 문서 대상 요약은 여전히 문서 요약이다.
        assert_eq!(
            classify("첨부한 보고서 핵심만 추려서 요약해줘").code,
            "summary:doc"
        );
    }

    #[test]
    fn ranked_excludes_non_positive_combined_scores() {
        // 표시점수는 후보 최소 1이라 신호 없음(폴백 0점)과
        // 구분된다. 음수 구분 신호 분야도 확률 점수는 양수다.
        for prompt in [
            "올해부터 시행되는 제도가 언제 적용되는지 확인해줘",
            "첨부한 보고서 핵심만 추려서 요약해줘",
            "하늘이 파랗게 보이는 원리를 설명해줘",
            "이 문장의 어색한 표현을 자연스럽게 고쳐줘",
        ] {
            let r = ranked(prompt);
            assert!(
                r.iter().all(|(_, score)| *score > 0),
                "prompt={prompt} ranked={r:?}"
            );
        }
    }

    #[test]
    fn ranked_top3_includes_proto_candidates() {
        // 키워드가 없어도 2층 후보가 순위에 들어 Top3가 비지 않는다.
        let r = ranked("원금 300만 원을 연 4% 복리로 5년 맡기면 만기에 얼마가 돼요?");
        assert_eq!(r.first().map(|(c, _)| c.as_str()), Some("math"), "{r:?}");
        assert!(r.len() >= 3, "{r:?}");
    }

    fn load_eval_set(json: &str) -> Vec<(String, String, String)> {
        let value: serde_json::Value = serde_json::from_str(json).expect("eval json");
        value
            .as_array()
            .expect("questions array")
            .iter()
            .map(|q| {
                (
                    q["id"].as_str().unwrap_or_default().to_string(),
                    q["expected"].as_str().unwrap_or_default().to_string(),
                    q["prompt"].as_str().unwrap_or_default().to_string(),
                )
            })
            .collect()
    }

    /// 임베딩 제거 주장 검증(수동 실행 전용):
    /// `cargo test ablation_embed -- --ignored --nocapture`
    /// 홀드아웃6(개발셋 강등) 60문항에서 결합 변형별 Top1/Top3를 잰다.
    /// 변형: 전체 / 임베딩 신호 완전 제거(모델 없음과 동일) /
    /// embed_weight=0만(해제·폴백은 임베딩 참조 유지) /
    /// embed_weight=0+강한키워드 해제 없음.
    #[test]
    #[ignore]
    fn ablation_embed_removed_holdout6() {
        let questions = load_eval_set("[]");
        assert_eq!(questions.len(), 60);
        let cached: Vec<(String, Signals)> = questions
            .iter()
            .map(|(_, expected, prompt)| (expected.clone(), signals(prompt)))
            .collect();
        let variants: Vec<(&str, Box<dyn Fn(&Signals) -> Vec<String>>)> = vec![
            (
                "full",
                Box::new(|sig: &Signals| ranked_codes_from_signals(sig, &DEFAULT_PARAMS)),
            ),
            (
                "embed_cleared",
                Box::new(|sig: &Signals| {
                    let cleared = Signals {
                        kw: sig.kw.clone(),
                        proto: sig.proto.clone(),
                        embed: std::collections::HashMap::new(),
                        probe: std::collections::HashMap::new(),
                        pairs: sig.pairs.clone(),
                        prompt_chars: sig.prompt_chars,
                    };
                    ranked_codes_from_signals(&cleared, &DEFAULT_PARAMS)
                }),
            ),
            (
                "embed_weight0",
                Box::new(|sig: &Signals| {
                    let params = CombineParams {
                        embed_weight: 0.0,
                        ..DEFAULT_PARAMS
                    };
                    ranked_codes_from_signals(sig, &params)
                }),
            ),
            (
                "embed_weight0_no_unlock",
                Box::new(|sig: &Signals| {
                    let params = CombineParams {
                        embed_weight: 0.0,
                        unlock_margin: f64::INFINITY,
                        ..DEFAULT_PARAMS
                    };
                    ranked_codes_from_signals(sig, &params)
                }),
            ),
        ];
        for (name, rank) in &variants {
            let (mut top1, mut top3) = (0usize, 0usize);
            for (expected, sig) in &cached {
                let ranked = rank(sig);
                if ranked.first() == Some(expected) {
                    top1 += 1;
                }
                if ranked.iter().take(3).any(|c| c == expected) {
                    top3 += 1;
                }
            }
            eprintln!(
                "ABLATION {name} top1={top1}/{} top3={top3}/{}",
                cached.len(),
                cached.len()
            );
        }
    }

    /// 학습 헤드 훈련용 신호 덤프(수동 실행 전용, 개발셋 120문항만):
    /// `cargo test dump_dev_signals -- --ignored --nocapture`
    /// 개발셋 120문항만 덤프한다(외부 실험용).
    #[test]
    #[ignore]
    fn dump_dev_signals() {
        let questions = load_eval_set("[]");
        assert_eq!(questions.len(), 120);
        let mut out = String::from("{\"fields\":[");
        for (i, field) in FIELDS.iter().enumerate() {
            if i > 0 {
                out.push(',');
            }
            out.push_str(&format!("{:?}", field.code));
        }
        out.push_str("],\"items\":[");
        for (i, (id, expected, prompt)) in questions.iter().enumerate() {
            let sig = signals(prompt);
            if i > 0 {
                out.push(',');
            }
            let kw: Vec<String> = FIELDS
                .iter()
                .map(|f| {
                    sig.kw
                        .iter()
                        .find(|(kf, _, _)| kf.code == f.code)
                        .map(|(_, s, _)| *s)
                        .unwrap_or(0)
                        .to_string()
                })
                .collect();
            let proto: Vec<String> = FIELDS
                .iter()
                .map(|f| format!("{:.6}", sig.proto.get(f.code).copied().unwrap_or(0.0)))
                .collect();
            let embed: Vec<String> = FIELDS
                .iter()
                .map(|f| match sig.embed.get(f.code) {
                    Some(v) => format!("{v:.6}"),
                    None => "null".to_string(),
                })
                .collect();
            let pairs: Vec<String> = sig
                .pairs
                .iter()
                .map(|(code, delta, _)| format!("[{code:?},{delta}]"))
                .collect();
            out.push_str(&format!(
                "{{\"id\":{id:?},\"expected\":{expected:?},\"prompt_chars\":{},\"kw\":[{}],\"proto\":[{}],\"embed\":[{}],\"pairs\":[{}]}}",
                sig.prompt_chars,
                kw.join(","),
                proto.join(","),
                embed.join(","),
                pairs.join(",")
            ));
        }
        out.push_str("]}");
        let path = std::env::var("FREEAIHUB_DEV_SIGNALS")
            .unwrap_or_else(|_| "/tmp/freeaihub_dev_signals.json".to_string());
        std::fs::write(&path, out).expect("신호 덤프 쓰기");
        eprintln!("DUMP_DEV_SIGNALS path={path} items={}", questions.len());
    }

    /// 개발셋120 + 프로토타입 LOO 측정 하네스(수동 실행 전용):
    /// `cargo test measure_dev_loo -- --ignored --nocapture`
    /// LOO는 예시문장 1개를 2·3층 합본/중심·최대문장에서 빼고
    /// 그 문장을 질의로 넣어 결합 Top1/Top3를 잰다. 홀드아웃
    /// 파일은 읽지 않는다.
    #[test]
    #[ignore]
    fn measure_dev_loo() {
        let codes_of = |sig: &Signals| -> Vec<String> {
            let combined = combined_from_signals(sig);
            if combined.is_empty() {
                vec!["general".to_string()]
            } else {
                combined.iter().map(|c| c.field.code.to_string()).collect()
            }
        };
        let questions = load_eval_set("[]");
        let (mut d1, mut d3) = (0usize, 0usize);
        for (_, expected, prompt) in &questions {
            let ranked = codes_of(&signals(prompt));
            if ranked.first() == Some(expected) {
                d1 += 1;
            }
            if ranked.iter().take(3).any(|c| c == expected) {
                d3 += 1;
            }
        }
        eprintln!(
            "MEASURE DEV top1={d1}/{} top3={d3}/{}",
            questions.len(),
            questions.len()
        );
        let (mut l1, mut l3, mut n) = (0usize, 0usize, 0usize);
        let (mut p1, mut e1) = (0usize, 0usize);
        let mut confusion: std::collections::HashMap<(String, String), usize> = Default::default();
        for (code, sentences) in crate::classify_proto::PROTOTYPES {
            for (index, sentence) in sentences.iter().enumerate() {
                let sig = signals_excluding(sentence, code, index);
                let ranked = codes_of(&sig);
                n += 1;
                if ranked.first().map(String::as_str) == Some(*code) {
                    l1 += 1;
                } else if let Some(got) = ranked.first() {
                    *confusion
                        .entry((code.to_string(), got.clone()))
                        .or_default() += 1;
                }
                if ranked.iter().take(3).any(|c| c == code) {
                    l3 += 1;
                }
                let proto_top = sig
                    .proto
                    .iter()
                    .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal));
                if proto_top.map(|(c, _)| *c) == Some(*code) {
                    p1 += 1;
                }
                let embed_top = sig
                    .embed
                    .iter()
                    .max_by(|a, b| a.1.partial_cmp(b.1).unwrap_or(std::cmp::Ordering::Equal));
                if embed_top.map(|(c, _)| *c) == Some(*code) {
                    e1 += 1;
                }
            }
        }
        eprintln!("MEASURE LOO top1={l1}/{n} top3={l3}/{n} proto_only_top1={p1}/{n} embed_only_top1={e1}/{n}");
        let mut pairs: Vec<_> = confusion.into_iter().collect();
        pairs.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        for ((expected, got), count) in pairs.iter().take(12) {
            eprintln!("MEASURE_CONFUSION {expected}->{got} {count}");
        }
    }

    /// 결정적 의사난수(xorshift64*). 학습 증강 재현용이며
    /// 보안 용도가 아니다.
    struct TrainRng(u64);

    impl TrainRng {
        fn next_u64(&mut self) -> u64 {
            let mut x = self.0;
            x ^= x >> 12;
            x ^= x << 25;
            x ^= x >> 27;
            self.0 = x;
            x.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }
        fn next_f64(&mut self) -> f64 {
            (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next_u64() % n as u64) as usize
        }
        /// 표준정규 근사(균일 12개 합-6).
        fn normal(&mut self) -> f64 {
            (0..12).map(|_| self.next_f64()).sum::<f64>() - 6.0
        }
    }

    /// 학습 증강: 원본 + 신호 탈락 3부 + 우연 키워드 2부 + 잡음 2부.
    /// 키워드 지배를 막고, 임베딩 없음(모델 손상)에서도
    /// 순위가 유지되게 한다.
    fn augment_head_samples(
        items: &[(RawSignals, usize)],
        rng: &mut TrainRng,
    ) -> Vec<(RawSignals, usize)> {
        let mut out = Vec::with_capacity(items.len() * 8);
        for (raw, label) in items {
            let label = *label;
            out.push((raw.clone(), label));
            let mut kw_masked = raw.clone();
            kw_masked.kw = [0.0; 24];
            out.push((kw_masked, label));
            let mut embed_masked = raw.clone();
            embed_masked.embed = [None; 24];
            // 프로브도 임베딩에서 나오므로 함께 가린다(모델·
            // 가중치 없음 상황과 같은 조건으로 학습한다).
            embed_masked.probe = [None; 24];
            out.push((embed_masked, label));
            let mut proto_masked = raw.clone();
            proto_masked.proto = [0.0; 24];
            out.push((proto_masked, label));
            for extra in [0.0, 3.0] {
                let mut incidental = raw.clone();
                let others: Vec<usize> = (0..24).filter(|i| *i != label).collect();
                let other = others[rng.below(others.len())];
                incidental.kw[other] = incidental.kw[other].max(raw.kw[label] + extra).max(6.0);
                out.push((incidental, label));
            }
            let mut noisy = raw.clone();
            for value in noisy.proto.iter_mut() {
                *value = (*value + rng.normal() * 0.05).clamp(0.0, 1.0);
            }
            for value in noisy.embed.iter_mut().flatten() {
                *value = (*value + rng.normal() * 0.01).clamp(-1.0, 1.0);
            }
            out.push((noisy, label));
            let mut kw_dropped = raw.clone();
            for value in kw_dropped.kw.iter_mut() {
                if rng.next_f64() < 0.3 {
                    *value = 0.0;
                }
            }
            kw_dropped.pair_pos = [0.0; 24];
            kw_dropped.pair_neg = [0.0; 24];
            out.push((kw_dropped, label));
        }
        out
    }

    /// 다항 로지스틱 회귀 학습(전배치 Adam, 결정적). 손실은
    /// 평균 교차엔트로피 + HEAD_L2/2 * ||w||^2.
    fn train_head_weights(samples: &[(RawSignals, usize)]) -> [f64; HEAD_DIM] {
        let features: Vec<[[f64; HEAD_DIM]; 24]> =
            samples.iter().map(|(raw, _)| head_features(raw)).collect();
        let mut weights = [0.0f64; HEAD_DIM];
        let mut m = [0.0f64; HEAD_DIM];
        let mut v = [0.0f64; HEAD_DIM];
        let n = samples.len() as f64;
        for step in 1..=2500u32 {
            let mut grad = [0.0f64; HEAD_DIM];
            for (index, (_, label)) in samples.iter().enumerate() {
                let logits: [f64; 24] = std::array::from_fn(|field| {
                    features[index][field]
                        .iter()
                        .zip(weights.iter())
                        .map(|(feature, weight)| feature * weight)
                        .sum()
                });
                let max_logit = logits.iter().copied().fold(f64::NEG_INFINITY, f64::max);
                let exp_sum: f64 = logits.iter().map(|l| (l - max_logit).exp()).sum();
                for field in 0..24 {
                    let prob = (logits[field] - max_logit).exp() / exp_sum;
                    let diff = prob - if field == *label { 1.0 } else { 0.0 };
                    for (g, feature) in grad.iter_mut().zip(features[index][field].iter()) {
                        *g += diff * feature / n;
                    }
                }
            }
            for index in 0..HEAD_DIM {
                grad[index] += HEAD_L2 * weights[index];
                m[index] = 0.9 * m[index] + 0.1 * grad[index];
                v[index] = 0.999 * v[index] + 0.001 * grad[index] * grad[index];
                let m_hat = m[index] / (1.0 - 0.9f64.powi(step as i32));
                let v_hat = v[index] / (1.0 - 0.999f64.powi(step as i32));
                weights[index] -= 0.05 * m_hat / (v_hat.sqrt() + 1e-8);
            }
        }
        weights
    }

    fn head_topk(items: &[(RawSignals, usize)], weights: &[f64; HEAD_DIM]) -> (usize, usize) {
        let (mut top1, mut top3) = (0usize, 0usize);
        for (raw, label) in items {
            let logits = head_logits(raw, weights);
            let mut order: Vec<usize> = (0..24).collect();
            order.sort_by(|a, b| {
                logits[*b]
                    .partial_cmp(&logits[*a])
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then(a.cmp(b))
            });
            if order[0] == *label {
                top1 += 1;
            }
            if order[..3].contains(label) {
                top3 += 1;
            }
        }
        (top1, top3)
    }

    /// 공개본 주의: 평가 문항 파일이 제외돼 아래 하네스(전부
    /// #[ignore] 수동 실행 전용)의 문항 JSON은 빈 배열("[]")이다.
    /// 문항을 복원하려면 각 "[]"를 원래 include_str!로 되돌린다.
    ///
    /// 강등 세트 전체(개발셋+홀드아웃1~9). 홀드아웃9 측정 뒤
    /// 강등돼 재학습 데이터가 됐으므로, 이 세트들의 수치는
    /// 참고 수치일 뿐 합격 판정이 아니다. 합격 판정은 새
    /// 홀드아웃10을 독립 작성·동결 뒤 측정해야 한다.
    const DEMOTED_SETS: &[(&str, &str, usize)] = &[
        ("dev", "[]", 120),
        ("holdout1", "[]", 60),
        ("holdout2", "[]", 60),
        ("holdout3", "[]", 60),
        ("holdout4", "[]", 60),
        ("holdout5", "[]", 60),
        ("holdout6", "[]", 60),
        ("holdout7", "[]", 60),
        ("holdout8", "[]", 86),
        ("holdout9", "[]", 86),
    ];

    /// 강등 세트 참고 수치 측정 하네스(수동 실행 전용):
    /// `cargo test measure_demoted -- --ignored --nocapture`
    /// 실사용 경로(ranked, general 폴백 포함)로 세트별
    /// Top1/Top3를 출력한다. 학습에 쓴 세트라 합격 판정이
    /// 아니다.
    #[test]
    #[ignore]
    fn measure_demoted_sets() {
        let (mut all1, mut all3, mut alln) = (0usize, 0usize, 0usize);
        for (name, json, expected_len) in DEMOTED_SETS {
            let questions = load_eval_set(json);
            assert_eq!(questions.len(), *expected_len, "{name}");
            let (mut top1, mut top3) = (0usize, 0usize);
            for (_, expected, prompt) in &questions {
                let ranked = ranked(prompt);
                if ranked.first().map(|(c, _)| c) == Some(expected) {
                    top1 += 1;
                }
                if ranked.iter().take(3).any(|(c, _)| c == expected) {
                    top3 += 1;
                }
            }
            eprintln!(
                "MEASURE_SET {name} top1={top1}/{} top3={top3}/{}",
                questions.len(),
                questions.len()
            );
            all1 += top1;
            all3 += top3;
            alln += questions.len();
        }
        eprintln!("MEASURE_SET all top1={all1}/{alln} top3={all3}/{alln}");
    }

    /// 선형 프로브 릿지 정규화 강도. 강등 세트 반복 5겹 CV에서
    /// λ 0.05~2.0 구간이 고원(Top1 평균 658~663.5/712)이라
    /// 중심값 0.3으로 둔다.
    const PROBE_LAMBDA: f64 = 0.3;

    /// 선형 프로브 학습: 원-핫 목표 릿지 회귀(중심화 포함).
    /// 반환은 (편향 24개, 가중치 24×384)이며 점수는
    /// `bias[f] + weights[f] · vec`다. 정규방정식은 촐레스키
    /// 분해로 푼다(A = XᵀX + λI는 양의 정부호다).
    fn train_probe(samples: &[(Vec<f32>, usize)]) -> ([f64; 24], Vec<Vec<f64>>) {
        let dim = crate::embed::EMBED_DIM;
        let n = samples.len() as f64;
        let mut mean = vec![0.0f64; dim];
        let mut label_mean = [0.0f64; 24];
        for (vector, label) in samples {
            for (acc, value) in mean.iter_mut().zip(vector.iter()) {
                *acc += *value as f64 / n;
            }
            label_mean[*label] += 1.0 / n;
        }
        // A(384×384)와 B(384×24)를 누적한다.
        let mut a = vec![vec![0.0f64; dim]; dim];
        let mut b = vec![[0.0f64; 24]; dim];
        let mut centered = vec![0.0f64; dim];
        for (vector, label) in samples {
            for d in 0..dim {
                centered[d] = vector[d] as f64 - mean[d];
            }
            for i in 0..dim {
                if centered[i] == 0.0 {
                    continue;
                }
                for j in i..dim {
                    a[i][j] += centered[i] * centered[j];
                }
                for f in 0..24 {
                    let target = if f == *label { 1.0 } else { 0.0 } - label_mean[f];
                    b[i][f] += centered[i] * target;
                }
            }
        }
        for i in 0..dim {
            for j in 0..i {
                a[i][j] = a[j][i];
            }
            a[i][i] += PROBE_LAMBDA;
        }
        // 촐레스키 분해 A = L·Lᵀ.
        let mut l = vec![vec![0.0f64; dim]; dim];
        for i in 0..dim {
            for j in 0..=i {
                let mut sum = a[i][j];
                for k in 0..j {
                    sum -= l[i][k] * l[j][k];
                }
                l[i][j] = if i == j {
                    assert!(sum > 0.0, "프로브 정규방정식이 양의 정부호가 아님");
                    sum.sqrt()
                } else {
                    sum / l[j][j]
                };
            }
        }
        // 분야별 우변을 전진·후진 대입으로 푼다. 해는 차원×분야.
        let mut solution = vec![[0.0f64; 24]; dim];
        for f in 0..24 {
            let mut y = vec![0.0f64; dim];
            for i in 0..dim {
                let mut sum = b[i][f];
                for k in 0..i {
                    sum -= l[i][k] * y[k];
                }
                y[i] = sum / l[i][i];
            }
            for i in (0..dim).rev() {
                let mut sum = y[i];
                for k in i + 1..dim {
                    sum -= l[k][i] * solution[k][f];
                }
                solution[i][f] = sum / l[i][i];
            }
        }
        // 분야×차원으로 뒤집고 중심화를 편향에 접어 넣는다:
        // score = Ym + (vec-mean)·W = (Ym-mean·W) + vec·W.
        let mut bias = [0.0f64; 24];
        let mut weights = vec![vec![0.0f64; dim]; 24];
        for f in 0..24 {
            let mut offset = label_mean[f];
            for d in 0..dim {
                weights[f][d] = solution[d][f];
                offset -= mean[d] * solution[d][f];
            }
            bias[f] = offset;
        }
        (bias, weights)
    }

    fn probe_scores_for(bias: &[f64; 24], weights: &[Vec<f64>], vector: &[f32]) -> [f64; 24] {
        std::array::from_fn(|f| {
            bias[f]
                + weights[f]
                    .iter()
                    .zip(vector.iter())
                    .map(|(weight, value)| weight * *value as f64)
                    .sum::<f64>()
        })
    }

    /// 학습 헤드+선형 프로브 재학습·교차검증 하네스(수동 전용):
    /// `cargo test train_head -- --ignored --nocapture` (src-tauri에서 실행.
    /// 디버그 빌드는 컴파일 시점에 박힌 소스 트리 `resources/`를 자동으로
    /// 찾는다. 과거 `FREEAIHUB_RESOURCE_DIR` 환경변수는 임의 DLL 로드 통로가
    /// 될 수 있어 제거됐으므로 지정해도 읽지 않는다. 릴리스 시험으로 돌리려면
    /// 시험 실행파일 옆(또는 그 아래 `resources/`)에 모델·런타임 파일이
    /// 있어야 하며, 없으면 임베딩 없이 학습되지 않게 아래에서 막는다.)
    /// 학습 데이터는 개발셋+강등된 홀드아웃1~9 전체 712문항이다.
    /// 프로브는 학습 겹 문항+프로토타입 762문장으로 겹 안에서
    /// 다시 학습해 교차검증 누수를 막고, 전체 적합 프로브는
    /// 사전계산 파일 프로브 구간에 다시 쓴다(파일 재생성).
    /// 헤드 설정(증강·Adam 2500회·L2 0.003)은 기존 그대로다.
    /// 출력 가중치를 HEAD_WEIGHTS에 그대로 옮긴다.
    #[test]
    #[ignore]
    fn train_head_demoted_all() {
        let mut set_ranges: Vec<(&str, usize, usize)> = Vec::new();
        let mut items: Vec<(RawSignals, usize)> = Vec::new();
        let mut vectors: Vec<Vec<f32>> = Vec::new();
        for (name, json, expected_len) in DEMOTED_SETS {
            let questions = load_eval_set(json);
            assert_eq!(questions.len(), *expected_len, "{name}");
            let start = items.len();
            for (_, expected, prompt) in &questions {
                let label = FIELDS
                    .iter()
                    .position(|f| f.code == expected)
                    .expect("강등 세트 분야 코드");
                items.push((raw_signals(&signals(prompt)), label));
                vectors.push(crate::embed::embed(prompt).expect("질의 임베딩"));
            }
            set_ranges.push((name, start, items.len()));
        }
        assert_eq!(items.len(), 712);
        eprintln!("HEAD_TRAIN items={} sets={}", items.len(), set_ranges.len());
        assert!(
            items
                .iter()
                .all(|(raw, _)| raw.embed.iter().any(|value| value.is_some())),
            "임베딩 신호 없음: 디버그 빌드로 실행하거나 시험 실행파일 옆 resources/에 모델·런타임을 두세요(환경변수 지정은 제거됨)"
        );
        // 프로토타입 벡터와 분야 라벨(FIELDS 순서와 같다).
        let proto_vectors = crate::embed::prototype_vectors().expect("프로토타입 벡터");
        let mut proto_samples: Vec<(Vec<f32>, usize)> = Vec::new();
        {
            let mut offset = 0usize;
            for (field, (_, sentences)) in crate::classify_proto::PROTOTYPES.iter().enumerate() {
                for _ in *sentences {
                    proto_samples.push((proto_vectors[offset].clone(), field));
                    offset += 1;
                }
            }
            assert_eq!(offset, proto_vectors.len());
        }
        // 지정한 문항 인덱스로 프로브를 학습해 전체 문항에
        // 프로브 점수를 채운 사본을 돌려준다.
        let with_probe = |train_indices: &[usize]| -> Vec<(RawSignals, usize)> {
            let mut samples: Vec<(Vec<f32>, usize)> = train_indices
                .iter()
                .map(|index| (vectors[*index].clone(), items[*index].1))
                .collect();
            samples.extend(proto_samples.iter().cloned());
            let (bias, weights) = train_probe(&samples);
            items
                .iter()
                .enumerate()
                .map(|(index, (raw, label))| {
                    let mut raw = raw.clone();
                    let scores = probe_scores_for(&bias, &weights, &vectors[index]);
                    raw.probe = std::array::from_fn(|f| Some(scores[f]));
                    (raw, *label)
                })
                .collect()
        };
        // 분야별 파일 순서 기준 5겹 층화 교차검증. 증강과 프로브
        // 학습은 학습 겹 안에서만 만든다.
        let mut fold_of = vec![0usize; items.len()];
        let mut seen: std::collections::HashMap<usize, usize> = Default::default();
        for (index, (_, label)) in items.iter().enumerate() {
            let count = seen.entry(*label).or_insert(0);
            fold_of[index] = *count % 5;
            *count += 1;
        }
        // 균형 분야 부분집합(홀드아웃8·9, 24분야 고른 분포) 수치도
        // 함께 잰다. 앞 세트들은 12분야만 있어 전체 수치만으로는
        // 분야 편향을 놓칠 수 있다.
        let balanced: Vec<bool> = {
            let mut flags = vec![false; items.len()];
            for (name, start, end) in &set_ranges {
                if *name == "holdout8" || *name == "holdout9" {
                    flags[*start..*end].fill(true);
                }
            }
            flags
        };
        let (mut cv_top1, mut cv_top3) = (0usize, 0usize);
        let (mut cv_bal_top1, mut cv_bal_top3, mut cv_bal_n) = (0usize, 0usize, 0usize);
        let mut corrupt_top1 = [0usize; 5];
        for fold in 0..5 {
            let train_indices: Vec<usize> = (0..items.len())
                .filter(|index| fold_of[*index] != fold)
                .collect();
            let probed = with_probe(&train_indices);
            let train_items: Vec<(RawSignals, usize)> = probed
                .iter()
                .enumerate()
                .filter(|(index, _)| fold_of[*index] != fold)
                .map(|(_, item)| item.clone())
                .collect();
            let test_items: Vec<(RawSignals, usize)> = probed
                .iter()
                .enumerate()
                .filter(|(index, _)| fold_of[*index] == fold)
                .map(|(_, item)| item.clone())
                .collect();
            let mut rng = TrainRng(1000 + fold as u64);
            let weights = train_head_weights(&augment_head_samples(&train_items, &mut rng));
            let (top1, top3) = head_topk(&test_items, &weights);
            cv_top1 += top1;
            cv_top3 += top3;
            let bal_items: Vec<(RawSignals, usize)> = probed
                .iter()
                .enumerate()
                .filter(|(index, _)| fold_of[*index] == fold && balanced[*index])
                .map(|(_, item)| item.clone())
                .collect();
            let (bal1, bal3) = head_topk(&bal_items, &weights);
            cv_bal_top1 += bal1;
            cv_bal_top3 += bal3;
            cv_bal_n += bal_items.len();
            // 오염 평가: 신호 제거 3종 + 우연 키워드 + 잡음.
            // 임베딩 제거는 프로브도 함께 제거한다.
            for kind in 0..5 {
                let mut rng = TrainRng(777);
                let corrupted: Vec<(RawSignals, usize)> = test_items
                    .iter()
                    .map(|(raw, label)| {
                        let mut raw = raw.clone();
                        match kind {
                            0 => raw.kw = [0.0; 24],
                            1 => {
                                raw.embed = [None; 24];
                                raw.probe = [None; 24];
                            }
                            2 => raw.proto = [0.0; 24],
                            3 => {
                                let others: Vec<usize> = (0..24).filter(|i| i != label).collect();
                                let other = others[rng.below(others.len())];
                                raw.kw[other] = raw.kw[other].max(raw.kw[*label] + 2.0).max(7.0);
                            }
                            _ => {
                                for value in raw.proto.iter_mut() {
                                    *value = (*value + rng.normal() * 0.05).clamp(0.0, 1.0);
                                }
                                for value in raw.embed.iter_mut().flatten() {
                                    *value = (*value + rng.normal() * 0.01).clamp(-1.0, 1.0);
                                }
                            }
                        }
                        (raw, *label)
                    })
                    .collect();
                corrupt_top1[kind] += head_topk(&corrupted, &weights).0;
            }
        }
        eprintln!(
            "HEAD_CV clean top1={cv_top1}/{} top3={cv_top3}/{} balanced top1={cv_bal_top1}/{cv_bal_n} top3={cv_bal_top3}/{cv_bal_n} corrupt_top1 kw_mask={} embed_mask={} proto_mask={} kw_incidental={} noise={} sum={}/{}",
            items.len(),
            items.len(),
            corrupt_top1[0],
            corrupt_top1[1],
            corrupt_top1[2],
            corrupt_top1[3],
            corrupt_top1[4],
            corrupt_top1.iter().sum::<usize>(),
            items.len() * 5
        );
        // 전체 적합: 프로브를 전체 문항+프로토타입으로 학습해
        // 사전계산 파일에 쓰고, 그 점수로 헤드를 학습한다.
        let all_indices: Vec<usize> = (0..items.len()).collect();
        let mut samples: Vec<(Vec<f32>, usize)> = all_indices
            .iter()
            .map(|index| (vectors[*index].clone(), items[*index].1))
            .collect();
        samples.extend(proto_samples.iter().cloned());
        let (bias, probe_weights) = train_probe(&samples);
        let bias_f32: Vec<f32> = bias.iter().map(|value| *value as f32).collect();
        let weights_f32: Vec<Vec<f32>> = probe_weights
            .iter()
            .map(|row| row.iter().map(|value| *value as f32).collect())
            .collect();
        let written = crate::embed::write_probe_section(&bias_f32, &weights_f32)
            .expect("프로브 구간 쓰기");
        eprintln!("PROBE_WRITTEN bytes={written}");
        let probed = with_probe(&all_indices);
        let mut rng = TrainRng(20261218);
        let weights = train_head_weights(&augment_head_samples(&probed, &mut rng));
        let (fit_top1, fit_top3) = head_topk(&probed, &weights);
        eprintln!(
            "HEAD_FIT top1={fit_top1}/{} top3={fit_top3}/{}",
            probed.len(),
            probed.len()
        );
        for (name, start, end) in &set_ranges {
            let (top1, top3) = head_topk(&probed[*start..*end], &weights);
            eprintln!(
                "HEAD_FIT_SET {name} top1={top1}/{} top3={top3}/{}",
                end - start,
                end - start
            );
        }
        for (name, weight) in HEAD_FEATURE_NAMES.iter().zip(weights.iter()) {
            eprintln!("HEAD_WEIGHT {name} {weight:.6}");
        }
        assert!(weights.iter().all(|w| w.is_finite()));
    }

}
