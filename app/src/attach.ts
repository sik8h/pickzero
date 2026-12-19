// PickZero 첨부 순수 로직(DO2): 파일명 정제·확장자 판정·구분자 무력화·
// 합산 길이·거부 요약·클립보드 경로 판정. 화면 상태와 분리해
// tools/check_attach_do2.mjs가 dist/attach.js를 직접 단위 검사합니다.
// 백엔드 service/chat_api.rs validate_attachments·neutralize_delimiters와
// 같은 규칙을 유지해야 합니다(한쪽만 바꾸면 프론트 통과 뒤 전송 거부가
// 다시 생깁니다).
import type { Attachment } from "./contract.js";

/** 첨부 확장자 허용목록 30종(백엔드 ALLOWED_EXTS와 동일). */
export const ATTACH_EXTS = new Set(["txt", "md", "markdown", "log", "csv", "json", "xml", "yaml", "yml", "toml", "ini",
  "rs", "ts", "tsx", "js", "jsx", "mjs", "py", "gd", "cs", "java", "c", "h", "cpp", "hpp", "go", "html", "css", "sh", "sql"]);

/** 대시로 읽히는 문자 집합(DO2): 하이픈·엔/엠 대시·수평선(U+2015)·
 * 피겨 대시(U+2012)·마이너스(U+2212)·박스 드로잉 수평선(U+2500 등)까지
 * 포함합니다. 백엔드 is_dash_variant와 같은 집합입니다. */
const DASH_VARIANT_CHARS =
  "-\u058A\u05BE\u1400\u1806\u2010\u2011\u2012\u2013\u2014\u2015\u2043\u2053\u2212"
  + "\u2500\u2501\u2504\u2505\u2508\u2509\u254C\u254D"
  + "\u2574\u2576\u2578\u257A\u257C\u257E\u2796\u2E17\u2E1A\u2E3A\u2E3B\u2E40"
  + "\u301C\u3030\u30A0\uFE31\uFE32\uFE58\uFE63\uFF0D"
  + "\u2017\u203E\u00AF\uFF3F";
/** 콜론 변형 표(EP2 결함17): 백엔드 is_colon_variant와 같은 집합.
 * 전각 콜론(U+FF1A)은 전각 접기에서 ':'가 됩니다. */
const COLON_VARIANT_SET = new Set(["\u02D0", "\u2982", "\uA789", "\u2236", "\uFE13", "\uFE55",
  "\u02F8", "\u205A", "\u16EC"]);
/** 결합문자(Mn·Me 주요 구간): 백엔드 error::is_combining_mark와 같은 집합. */
const COMBINING_MARK_RE =
  /^[\u0300-\u036F\u1AB0-\u1AFF\u1DC0-\u1DFF\u20D0-\u20FF\uFE00-\uFE0F\uFE20-\uFE2F\u{E0100}-\u{E01EF}]$/u;
const isCombiningMark = (ch: string): boolean => COMBINING_MARK_RE.test(ch);
/** 판정 정규화에서 지우는 보이지 않는 문자: 서식(Cf)·결합문자·제어문자(Cc, 탭 제외). */
const isInvisibleChar = (ch: string): boolean => {
  const code = ch.codePointAt(0) ?? 0;
  return isFormatChar(ch) || isCombiningMark(ch)
    || ((code < 0x20 || (code >= 0x7F && code <= 0x9F)) && code !== 0x09);
};
/** 공백 판정: JS \s에 없는 U+0085(NEL)를 명시합니다(EP2 결함11).
 * 백엔드 char::is_whitespace는 NEL을 공백으로 봐, 빼면 합산 길이가
 * 1자 어긋납니다. */
const isAttachWhitespace = (ch: string): boolean => /\s/u.test(ch) || ch === "\u0085";
const DASH_VARIANT_SET = new Set([...DASH_VARIANT_CHARS]);
const DASH_VARIANT_RE = new RegExp(
  `[${[...DASH_VARIANT_CHARS].map((c) => `\\u{${(c.codePointAt(0) ?? 0).toString(16)}}`).join("")}]`, "gu");
const isDashVariant = (ch: string): boolean => DASH_VARIANT_SET.has(ch);

/** 서식 문자(Cf 전체) 판정. 백엔드 error::is_format_char와 같은 집합. */
const FORMAT_CHAR_RE =
  /^[\u00AD\u0600-\u0605\u061C\u06DD\u070F\u0890\u0891\u08E2\u180E\u200B-\u200F\u202A-\u202E\u2060-\u2064\u2066-\u206F\uFEFF\uFFF9-\uFFFB\u{110BD}\u{110CD}\u{13430}-\u{1343F}\u{1BCA0}-\u{1BCA3}\u{1D173}-\u{1D182}\u{E0001}\u{E0020}-\u{E007F}]$/u;
const isFormatChar = (ch: string): boolean => FORMAT_CHAR_RE.test(ch);

/** 파일명에서 지우는 문자: 제어문자(Cc)·대괄호·서식 문자(Cf 전체). */
const ATTACH_NAME_STRIP_RE =
  /[\u0000-\u001F\u007F-\u009F\[\]\u00AD\u0600-\u0605\u061C\u06DD\u070F\u0890\u0891\u08E2\u180E\u200B-\u200F\u202A-\u202E\u2060-\u2064\u2066-\u206F\uFEFF\uFFF9-\uFFFB\u{110BD}\u{110CD}\u{13430}-\u{1343F}\u{1BCA0}-\u{1BCA3}\u{1D173}-\u{1D182}\u{E0001}\u{E0020}-\u{E007F}]/gu;
const NAME_EDGE_WS_RE =
  /^[\s\u0085\u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]+|[\s\u0085\u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000]+$/g;
const NAME_WS = "[ \\t\\u0085\\u00A0\\u1680\\u2000-\\u200A\\u2028\\u2029\\u202F\\u205F\\u3000]";
const DASH_CLUSTER_RE = new RegExp(`-(?:${NAME_WS}*-)+`, "g");

/** 파일명 정제 단일 규칙: 표시·전송·민감 검사 출처가 모두 이 결과를
 * 씁니다. 제어문자·대괄호·서식 문자 제거, 대시 변형(유니코드 대시·
 * 박스 문자 포함)은 일반 하이픈으로 바꾸고, 공백으로 끊긴 형태까지
 * 하이픈 뭉치를 하나로 줄여 파일명 속 인라인 구분자 위조
 * ("── 첨부 파일 끝:"·"- - 첨부 파일 끝:")를 막습니다(DO2).
 * 앞뒤 공백을 떼고 100자를 넘으면 확장자를 보존해 자릅니다. */
export function cleanAttachmentName(name: string): string {
  // 거대 이름은 앞부분만 정제합니다(EQ2 결함3): 표시명은 100자
  // 상한이고 원본 1,024자 초과는 백엔드·모의가 거부하므로,
  // 여기서 전량을 복제·정제할 이유가 없습니다. 확장자 접미사는
  // 이름 끝에서 따로 보존합니다.
  const bounded = name.length > 4096
    ? name.slice(0, 2048) + name.slice(-64)
    : name;
  const raw = [...bounded.replace(ATTACH_NAME_STRIP_RE, "")]
    .filter((ch) => !isCombiningMark(ch)).join("")
    .replace(DASH_VARIANT_RE, "-")
    .replace(DASH_CLUSTER_RE, "-")
    .replace(NAME_EDGE_WS_RE, "");
  if (!raw) return "이름 없는 파일";
  const chars = [...raw];
  if (chars.length <= 100) return raw;
  // 확장자는 정제된 이름에서 뽑습니다(백엔드와 동일). 원본에서 뽑으면
  // 대괄호·제로폭이 낀 확장자("a.t[x]t")에서 판정이 어긋납니다(DO2).
  const ext = attachmentExtOf(raw);
  // 허용 확장자일 때만 접미사를 보존합니다. 긴 가짜 확장자를 그대로
  // 붙이면 100자 상한을 넘긴 표시 이름이 됩니다.
  if (!ext || !ATTACH_EXTS.has(ext)) return chars.slice(0, 100).join("");
  const suffix = `.${ext}`;
  const keep = Math.max(0, 100 - [...suffix].length);
  return chars.slice(0, keep).join("") + suffix;
}

/** 정제된 파일명의 확장자 판정(백엔드와 동일): 마지막 점 뒤를 trim해
 * ASCII 소문자로 바꾸고, 점 앞부분이 공백뿐이면 확장자 없음으로 봅니다.
 * 스템이 공백·제로폭뿐인 이름(" .txt"·"\u200B.txt")은 정제 뒤 ".txt"가
 * 되어 여기서 빈 확장자로 사전 거부됩니다(DO2). 반대로 "a. txt"·
 * "a.txt "처럼 백엔드가 허용하는 형태는 프론트도 허용합니다. */
export function attachmentExtOf(cleanedName: string): string {
  const dot = cleanedName.lastIndexOf(".");
  if (dot < 0) return "";
  const stem = cleanedName.slice(0, dot);
  if (!stem.trim()) return "";
  return cleanedName.slice(dot + 1).trim()
    .replace(/[A-Z]/g, (c) => c.toLowerCase());
}

/** 확장자 거부 사유(EP2 결함14): 확장자 없음·끝점·스템 빔·미지원을
 * 가려 안내가 실제 원인과 맞게 합니다. 허용이면 null입니다. */
export type AttachmentExtReject =
  | "empty-stem" | "no-extension" | "trailing-dot" | "unsupported";
export function attachmentExtRejectReason(
  cleanedName: string,
): AttachmentExtReject | null {
  const dot = cleanedName.lastIndexOf(".");
  if (dot < 0) return "no-extension";
  if (!cleanedName.slice(0, dot).trim()) return "empty-stem";
  const ext = attachmentExtOf(cleanedName);
  if (!ext) return "trailing-dot";
  return ATTACH_EXTS.has(ext) ? null : "unsupported";
}

/** 선두 BOM 제거(EP2 결함16): 파일 머리 BOM이 본문 첫 글자로
 * 전송·합산되지 않게 합니다(백엔드·모의와 동일). */
export function stripLeadingBom(text: string): string {
  // 이중 BOM까지 모두 제거합니다(EV2 결함7, 백엔드·모의와 동일).
  return text.replace(/^\uFEFF+/, "");
}

/** 첨부 파일당 상한(바이트, 백엔드와 동일). */
export const ATTACH_MAX_BYTES = 200 * 1024;
/** 읽기 전 크기 선검사 여유분(EV2 결함7): BOM(3바이트)이 붙어
 * 상한을 조금 넘긴 파일은 백엔드가 BOM 제거 뒤 허용하므로,
 * 선두 BOM 최대 8개분까지는 읽은 뒤 본문 크기로 판정합니다. */
export const ATTACH_BOM_ALLOWANCE_BYTES = 24;

/** 인코딩 깨짐 판정 순수함수(EP2 결함16, RX UM1 완화): 치환문자
 * (U+FFFD)와 탭·줄바꿈을 뺀 제어문자(Cc) 비율이 1%를 넘으면
 * UTF-8이 아닌 파일로 봅니다. 단, 정상 로그의 ANSI 이스케이프
 * 시퀀스(CSI·OSC·단일 문자 시퀀스)는 제어문자로 세지 않아
 * 색상 로그를 거부하지 않습니다. 반대로 치환문자는 3개부터
 * 깨짐으로 봅니다(긴 ASCII 본문에 섞인 치환문자 3개가 통과하던
 * 반대 방향 어긋남 해소). 백엔드 validate_attachments와 같은
 * 기준이며 화면·모의가 함께 씁니다. */
export function isLikelyBrokenEncoding(text: string): boolean {
  const chars = [...text];
  let bad = 0;
  let replaced = 0;
  for (let i = 0; i < chars.length; i++) {
    const code = chars[i]?.codePointAt(0) ?? 0;
    if (code === 0x1B) {
      const next = chars[i + 1]?.codePointAt(0) ?? -1;
      if (next === 0x5B) { // CSI: 파라미터· 중간 문자 뒤 최종 문자까지
        let j = i + 2;
        while (j < chars.length) {
          const c = chars[j]?.codePointAt(0) ?? 0;
          j++;
          if (c >= 0x40 && c <= 0x7E) break;
          if (!(c >= 0x20 && c <= 0x3F)) break;
        }
        i = j - 1;
        continue;
      }
      if (next === 0x5D) { // OSC: BEL 또는 ESC \ 종료까지
        let j = i + 2;
        while (j < chars.length) {
          const c = chars[j]?.codePointAt(0) ?? 0;
          if (c === 0x07) { j++; break; }
          if (c === 0x1B && (chars[j + 1]?.codePointAt(0) ?? -1) === 0x5C) {
            j += 2; break;
          }
          j++;
        }
        i = j - 1;
        continue;
      }
      if (next >= 0x20 && next <= 0x7E) { i++; continue; } // 단일 문자 시퀀스
      bad++; // 짝 없는 ESC는 제어문자로 셉니다.
      continue;
    }
    if (code === 0xFFFD) replaced++;
    else if ((code < 0x20 || (code >= 0x7F && code <= 0x9F))
      && code !== 0x09 && code !== 0x0A && code !== 0x0D) bad++;
  }
  const total = chars.length;
  // EV2 결함7 + RX UM1: 비율 1% 이하라도 제어문자 4개 이상 또는
  // 치환문자 3개 이상이면 깨진 인코딩으로 봅니다(백엔드 동일).
  return total > 0 && ((bad + replaced) * 100 > total
    || bad >= 4 || replaced >= 3);
}

/** 확장자 거부 안내 라벨(화면·잔여 파일 분류 공용). 허용이면 null. */
export function attachmentExtRejectLabel(cleanedName: string): string | null {
  switch (attachmentExtRejectReason(cleanedName)) {
    case "empty-stem":
      return "이름이 비어 있음(공백·보이지 않는 문자만 있는 이름)";
    case "no-extension":
      return "확장자 없음(.txt·.md 같은 확장자가 있는 텍스트·마크다운·코드 파일만 가능)";
    case "trailing-dot":
      return "이름이 점으로 끝나 확장자 없음(.txt·.md 같은 확장자를 붙여 주세요)";
    case "unsupported":
      return "붙일 수 없는 종류(텍스트·마크다운·코드 파일만 가능)";
    default:
      return null;
  }
}

/** 크기 0 항목 거부 라벨(EV2 결함7): 폴더명이 자료.txt처럼 허용
 * 확장자로 끝나면 폴백에서 빈 파일과 가를 수 없어, 폴더 가능성까지
 * 함께 안내합니다. */
export const ATTACH_EMPTY_OR_FOLDER_LABEL =
  "내용이 비어 있거나 폴더임(폴더 안 파일을 직접 첨부해 주세요)";

/** 읽기 전 거부 라벨: 확장자·크기 선검사·크기 0. 통과하면 null이며
 * 본문 검사는 attachmentContentRejectLabel이 맡습니다. 칸 상한 뒤
 * 잔여 파일 분류도 같은 순서를 써 오분류를 막습니다(EV2 결함7). */
export function attachmentPreReadRejectLabel(file: {
  name: string; size: number;
}): string | null {
  const extLabel = attachmentExtRejectLabel(cleanAttachmentName(file.name));
  if (extLabel) return extLabel;
  if (file.size > ATTACH_MAX_BYTES + ATTACH_BOM_ALLOWANCE_BYTES)
    return "200KB 초과";
  if (file.size === 0) return ATTACH_EMPTY_OR_FOLDER_LABEL;
  return null;
}

/** 읽은 본문(BOM 제거 뒤) 거부 라벨: 크기·빈 본문·인코딩. */
export function attachmentContentRejectLabel(text: string): string | null {
  if (new Blob([text]).size > ATTACH_MAX_BYTES)
    return "읽은 뒤 200KB 초과(UTF-8로 저장 필요)";
  if (isEmptyAttachmentText(text)) return "내용이 비어 있음";
  if (isLikelyBrokenEncoding(text))
    return "글자 깨짐(UTF-8로 저장 필요)";
  return null;
}

/** 폴더로 보이는 항목 판정(EP2 결함15): 드래그·붙여넣기 폴백
 * (items 없이 files만 오는 경우)에서 폴더는 크기 0·종류 없음으로
 * 옵니다. 빈 파일과 완전히 가를 수는 없어 "폴더로 보이는" 안내에
 * 씁니다. 허용 확장자로 끝나는 폴더명(자료.txt)은 여기서 거르지
 * 못하고 크기 0 거부 라벨이 폴더 가능성까지 안내합니다(EV2 결함7). */
export function isLikelyFolderFile(file: {
  name: string; size: number; type: string;
}): boolean {
  return file.size === 0 && !file.type
    && attachmentExtRejectReason(cleanAttachmentName(file.name)) !== null;
}

/** 빈 첨부 판정(DO2): 공백·제어문자·서식 문자만 있으면 내용이 없는
 * 파일로 봅니다. 백엔드 validate_attachments의 빈 본문 거부와 같습니다. */
const EMPTY_TEXT_RE =
  /[^\s\u0000-\u001F\u007F-\u009F\u0300-\u036F\u1AB0-\u1AFF\u1DC0-\u1DFF\u20D0-\u20FF\uFE00-\uFE0F\uFE20-\uFE2F\u{E0100}-\u{E01EF}\u00AD\u0600-\u0605\u061C\u06DD\u070F\u0890\u0891\u08E2\u180E\u200B-\u200F\u202A-\u202E\u2060-\u2064\u2066-\u206F\uFEFF\uFFF9-\uFFFB\u{110BD}\u{110CD}\u{13430}-\u{1343F}\u{1BCA0}-\u{1BCA3}\u{1D173}-\u{1D182}\u{E0001}\u{E0020}-\u{E007F}]/u;
export function isEmptyAttachmentText(text: string): boolean {
  return !EMPTY_TEXT_RE.test(text);
}

/** 첨부 본문 속 구분자 표기 무력화(백엔드 neutralize_delimiters 미러).
 * 합산 추정이 전송본 실제 길이와 어긋나지 않게, 무력화로 늘어나는
 * 길이("--" → "- - ")까지 반영하려고 프론트에도 같은 변환을 둡니다. */
export function neutralizeAttachmentDelimiters(text: string): string {
  const normalize = (line: string): string => {
    let out = "";
    let prevSpace = false;
    for (const ch of line) {
      if (isInvisibleChar(ch)) continue;
      const code = ch.codePointAt(0) ?? 0;
      // 전각 밑줄(U+FF3F)은 전각 접기보다 대시 판정을 먼저 해야
      // "_"가 아니라 "-"로 봅니다(EV2 결함8, 백엔드와 동일).
      const c = isDashVariant(ch) ? "-"
        : COLON_VARIANT_SET.has(ch) ? ":"
        : code >= 0xFF01 && code <= 0xFF5E
          ? String.fromCodePoint(code - 0xFEE0)
          : ch === "\u3000" || ch === "\u0085" ? " "
          : ch;
      if (isAttachWhitespace(c)) {
        if (prevSpace) continue;
        prevSpace = true;
        out += " ";
      } else {
        prevSpace = false;
        out += c;
      }
    }
    return out;
  };
  const looksLikeDelimiter = (line: string): boolean => {
    // 키워드 글자가 아예 없으면 정규화를 건너뜁니다(긴 본문 비용 절감).
    // 제로폭·공백으로 끊긴 형태도 "첨"·"부" 자체는 남아 있습니다.
    if (!line.includes("첨") || !line.includes("부")) return false;
    const compact = normalize(line).replace(/ /g, "");
    for (const keyword of ["첨부파일시작:", "첨부파일끝:"]) {
      let searchFrom = 0;
      for (;;) {
        const pos = compact.indexOf(keyword, searchFrom);
        if (pos < 0) break;
        let dashes = 0;
        for (let i = pos - 1; i >= 0 && compact[i] === "-"; i--) dashes++;
        if (dashes >= 2) return true;
        searchFrom = pos + keyword.length;
      }
    }
    return false;
  };
  return text.split("\n").map((line) => {
    if (!looksLikeDelimiter(line)) return line;
    const chars = [...line];
    let out = "";
    let i = 0;
    while (i < chars.length) {
      const ch = chars[i] as string;
      if (isDashVariant(ch)) {
        let j = i;
        let dashes = 0;
        while (j < chars.length) {
          const cj = chars[j] as string;
          if (!(isDashVariant(cj) || isInvisibleChar(cj)
            || isAttachWhitespace(cj))) break;
          if (isDashVariant(cj)) dashes++;
          j++;
        }
        if (dashes >= 2) {
          out += "- - ";
          i = j;
          continue;
        }
      }
      out += ch;
      i++;
    }
    return out;
  }).join("\n");
}

/** 코드포인트 수(백엔드 chars().count()와 동일). */
const charCount = (s: string): number => {
  let n = s.length;
  for (let i = 1; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c >= 0xDC00 && c <= 0xDFFF) {
      const prev = s.charCodeAt(i - 1);
      if (prev >= 0xD800 && prev <= 0xDBFF) n--;
    }
  }
  return n;
};

/** 첨부 1건이 전송본에서 차지하는 글자 수(구분자 포함). 본문은
 * 백엔드 무력화 뒤 길이로 셉니다(DO2: "--"가 "- - "로 늘어나는
 * 만큼 합산 추정이 실제 전송본보다 작아지지 않게 합니다). */
const attachmentCharCache = new WeakMap<Attachment, number>();
export function attachmentCombinedChars(a: Attachment): number {
  const cached = attachmentCharCache.get(a);
  if (cached !== undefined) return cached;
  const n = charCount(`\n\n--- 첨부 파일 시작: ${a.name} ---\n`)
    + charCount(neutralizeAttachmentDelimiters(a.text))
    + charCount(`\n--- 첨부 파일 끝: ${a.name} ---`);
  attachmentCharCache.set(a, n);
  return n;
}

/** 첨부 거부 1건(사유 라벨 + 표시 이름). */
export interface AttachReject { label: string; name: string }

/** 대량 거부 요약(DO2): 파일마다 토스트를 띄우면 큐 상한에 밀려
 * 앞선 안내가 사라지므로, 사유별로 묶어 한 번에 알립니다. 예시
 * 이름은 사유당 2개까지만 보여 요약이 길어지지 않게 합니다. */
export function summarizeAttachRejections(
  rejects: ReadonlyArray<AttachReject>,
): string {
  const groups = new Map<string, string[]>();
  for (const r of rejects) {
    const names = groups.get(r.label);
    if (names) names.push(r.name);
    else groups.set(r.label, [r.name]);
  }
  const short = (name: string): string => {
    const chars = [...name];
    return chars.length > 24 ? `${chars.slice(0, 24).join("")}…` : name;
  };
  return [...groups.entries()].map(([label, names]) => {
    const examples = names.slice(0, 2).map(short).join(", ");
    const rest = names.length > 2 ? ` 외 ${names.length - 2}개` : "";
    return `${label} ${names.length}개(예: ${examples}${rest})`;
  }).join(", ");
}

/** 클립보드 텍스트가 복사한 파일의 경로 메아리인지 판정(DO2).
 * 탐색기에서 파일을 복사하면 text/plain에 전체 경로가 함께 실려
 * 오는데, 그 경로는 질문에 넣지 않습니다. 반대로 파일과 진짜
 * 텍스트를 함께 복사한 경우(모든 줄이 경로 메아리가 아님)는
 * 텍스트를 버리지 않고 그대로 붙여넣게 합니다. */
export function isClipboardPathEcho(
  text: string, names: ReadonlyArray<string>,
): boolean {
  if (!names.length) return false;
  const lines = text.split(/\r\n|\r|\n/)
    .map((line) => line.trim()).filter(Boolean);
  if (!lines.length) return false;
  return lines.every((line) => {
    const unquoted = line.length >= 2
      && ((line.startsWith('"') && line.endsWith('"'))
        || (line.startsWith("'") && line.endsWith("'")))
      ? line.slice(1, -1) : line;
    if (names.includes(unquoted)) return true;
    const pathLike = /^[a-zA-Z]:[\\/]/.test(unquoted)
      || unquoted.startsWith("\\\\")
      || /^file:\/\//i.test(unquoted)
      || unquoted.startsWith("/");
    if (!pathLike) return false;
    const base = unquoted.replace(/\\/g, "/").replace(/\/+$/, "")
      .split("/").pop() ?? "";
    let decoded = base;
    try { decoded = decodeURIComponent(base); } catch { /* 원문 유지 */ }
    return names.includes(base) || names.includes(decoded);
  });
}
