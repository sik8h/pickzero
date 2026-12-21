# 설치·제거 고지 (Installer Notices)

기준 버전: PickZero 0.6.7. 이 문서는 NSIS 설치파일 설정
(`app/src-tauri/tauri.conf.json`)과 제거 시 잔류 데이터, 번들 자산 현황을
기록합니다. Windows 실기 설치·제거 실동작은 아직 미확인입니다.

## 설치파일 설정

- 게시자(publisher): `PickZero contributors`
  (근거: 저장소 `LICENSE`의 `Copyright (c) 2026 PickZero contributors`.
  그 밖의 게시자명은 문서 근거가 없어 쓰지 않습니다.)
- 라이선스: `MIT`, 라이선스 파일 `licenses/LICENSE-MIT.txt`
  (저장소 루트 `LICENSE`와 동일 내용. NSIS 설치 마법사에 표시됩니다.)
  설치 마법사의 라이선스 화면에는 이 MIT 라이선스만 표시되며,
  제3자 고지(`THIRD_PARTY_NOTICES.md`)로는 설치 마법사에서 도달할
  수 없습니다. 제3자 고지는 설치 뒤 설치 폴더의 `licenses/` 또는
  저장소에서 확인해야 합니다. `licenseFile`은 계약 가드
  (`check_contract.sh` 16·18번)가 `licenses/LICENSE-MIT.txt`로
  고정하고 있어, 이 사실은 설정 변경이 아니라 이 고지로 알립니다.
- 프론트 강제 빌드: `build.beforeBuildCommand` =
  `npm --prefix src run build`. `cargo tauri build`가 번들 전에
  프로덕션 프론트(`app/dist/`, 모의 번들 `mock.js` 제외)를 다시 만들므로,
  낡은 `dist`가 설치파일에 들어가지 않습니다. 단, 이 명령은 의존성을
  설치하지 않습니다. `cargo tauri build` 전에 `app/src`에서 `npm ci`를
  먼저 끝내 `node_modules`를 준비해야 하며, 준비가 없으면
  `beforeBuildCommand` 단계에서 빌드가 실패합니다.
  (실행 기준 디렉터리는 `app/`이며, Windows 실기 빌드에서 최종 확인이
  필요합니다 — 미확인.)
- 설치 방식: 현재 사용자 설치(`currentUser`), 언어 한국어·영어,
  WebView2는 부트스트랩 동봉(`embedBootstrapper`)이라 런타임이 없는
  PC에서는 설치 중 다운로드에 인터넷이 필요합니다.
- 설치파일은 미서명이라 Windows SmartScreen 경고가 뜰 수 있습니다.

## 제거 시 잔류하는 것 (자동 삭제 안 됨)

프로그램을 제거해도 아래는 자동으로 지워지지 않습니다. 제거 마지막
단계에서 설치파일이 이 사실을 알리는 안내창을 띄웁니다
(`app/src-tauri/installer-hooks.nsh`, 업데이트·무인 제거 시에는 표시
생략). 안내창 문구는 잔류 위치와 직접 삭제 방법을 그 창 안에 모두
적은 자기완결형이며, 설치본에 동봉되지 않은 이 문서를 참조하라고
안내하지 않습니다. 안내창은 고지만 하며 아무것도 삭제하지 않습니다. 재설치 시
기록·설정·키를 그대로 쓰기 위한 의도된 동작입니다.
안내창 문구는 영어 전용이며 한국어 번역이 없습니다(NSIS 스크립트
인코딩이 Windows 실기에서 미확인이라 ASCII 영어로 유지). 한국어
설명은 이 문서의 아래 목록이 기준입니다.

- 앱 데이터 폴더 `%APPDATA%\com.freeaihub.app\`
  - `freeaihub.db`: 기록·사용량·라우팅 기록·설정·메모리
  - `freeaihub.db.bak-*`: DB 형식 변경 전 백업(새 백업을 만든 직후에만
    방금 만든 것과 버전이 가장 큰 기존 백업 1개를 합쳐 최대 2개까지
    남기도록 정리하며, 그 밖의 시점·패턴 밖 파일·정리 실패 시에는
    2개보다 많이 남을 수 있습니다).
    본문 저장을 켰다면 옛 기록 본문이 백업에 남아 있을 수 있습니다.
- Windows 자격 증명 관리자(Credential Manager)의 `FreeAIHub`
  서비스명 항목: 업체별 API 키 원문.
- 사용자가 직접 내보낸 파일(마크다운 내보내기 등)과 업체 쪽에 이미
  전송된 데이터.

완전히 지우려면 제거 뒤 위 데이터 폴더와 자격 증명 관리자의
`FreeAIHub` 항목을 직접 삭제하세요. 앱 안의 기록 전부삭제는 백업
파일·키·내보낸 파일을 지우지 않습니다.

## VC 런타임 고지 정합

Microsoft Visual C++ 런타임 DLL 10종은 오픈소스가 아니며 Microsoft
재배포 조건이 적용됩니다. 이 프로젝트는 배포 주체의 Visual Studio
라이선스 보유(재배포 자격)를 확인하지 않았고, 보유하고 있다고
주장하지 않습니다. 공개 배포 전에 보유 확인이 필요합니다. 공식
`vc_redist` 설치 패키지를 동봉해 배포하는 것도 재배포라 같은
Visual Studio 라이선스 자격이 필요하며, 자격 확인을 대신하는 대안이
아닙니다. 자격이 확인되지 않는 동안 VC 런타임을 포함한 설치파일의
공개 배포는 보류합니다.
상세는 `THIRD_PARTY_NOTICES.md` 3절을 보세요.

## 번들 자산 현황 (삭제 결정 대기 — 임의 삭제 금지)

아래는 실측 현황 기록이며, 삭제 여부는 별도 결정 항목입니다.
이 문서 작성 시점에는 어느 것도 삭제하지 않았습니다.

- 아이콘: 내부 원본 트리의 `app/src-tauri/icons/` 아래 총 52개
  파일(Android 17개·iOS 18개·루트 17개)입니다.
  `tauri.conf.json`의 `bundle.icon`이 참조하는 것은 루트 5개
  (`32x32.png`, `128x128.png`, `128x128@2x.png`, `icon.icns`,
  `icon.ico`)이고, 참조 5개를 제외한 루트 미참조는 12개입니다.
  Android 17개와 iOS 18개도 현재 NSIS 번들에서 참조되지 않습니다.
  `app/tools/generate_icon.py`의 생성 범위는 50개(루트 17개·iOS
  18개·Android PNG 15개)이며, Android XML 2개
  (`mipmap-anydpi-v26/ic_launcher.xml`,
  `values/ic_launcher_background.xml`)는 생성하지 않습니다. 그 XML
  2개는 공개본에도 들어 있고, 아이콘 바이너리 50개는 공개본에
  포함되지 않아 빌드 전에 재생성해야 합니다.
- 화면 캡처: 내부 원본 트리의 `app/screenshots/` 아래 PNG 총
  52장(하위 폴더 `bb2/` 8장 포함)입니다. 파일명으로 참조되는 것은
  15장이고, 미참조는 37장입니다(2026-12-19 재계수, 참조 판정은
  `tmp/`를 제외한 저장소 문서·스크립트와 `screenshots/README.md`에서
  파일명이 등장하는지 기준). 캡처는 전부 모의 미리보기이며 실화면이
  아닙니다. 공개본에는 캡처 PNG가 0장이며 루트 README 4종 모두
  캡처 이미지를 임베드하지 않습니다.
