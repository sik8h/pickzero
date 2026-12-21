> **과거 결정 기록** (0.6.0 문서 정합, 2026-12-18 표기): 이 문서는 작성 당시의 설계·조사 기록이다.
> 현행 구조·수치는 `design/현재구조.md`, IPC 계약은 `app/CONTRACT.md`, 현재 구조는 `design/현재구조.md`가 우선한다.

# 10 ort Windows 교차빌드 스파이크 실측 (2026-12-17)

판정: **ort `load-dynamic` + MS 공식 `onnxruntime.dll` 동봉 확정 가능** — 이 VM에서 교차빌드 성공, exe 0.26MiB + DLL 16.45MiB, NSIS 증가 추정 +4.31MiB(설치파일 총 약 5.85MiB, 모델 제외). **ort 정적(`download-binaries`)은 이 VM에서 불가** — pyke CDN이 전 아티팩트 403 차단(링크 성패 이전에 다운로드 단계 실패). 순수 Rust 대안은 전부 빌드 성공했으나 tract exe 13.99MiB로 예상보다 큼.

조건: rustc 1.100.1, cargo-xwin 0.25.0, target `x86_64-pc-windows-msvc`, profile `strip=true, opt-level="z"`(08 스파이크와 동일), TMPDIR=workspace. 최소 프로그램 = 모델 파일 로드 + 세션 생성 + [1,4] f32 입력 1회 추론(burn만 텐서 연산, 아래 참조).

## 실측 수치 원문 (바이트 / MiB / xz-9 압축=NSIS LZMA 대리 지표)

| 대상 | 버전 | exe 바이트 | MiB | xz-9 바이트 | NSIS 추정 총량* | 빌드 시간 |
|---|---|---|---|---|---|---|
| hello 기준선(08) | - | 130048 | 0.12 | 56748 | 1.54MiB(실측) | - |
| **ort load-dynamic exe** | ort 2.0.0-rc.15 | 273408 | 0.26 | 103996 | - | 14초 |
| **onnxruntime.dll (MS 공식)** | ORT 1.31.0 win-x64 | 17253176 | 16.45 | 4475788 | - | - |
| **ort 동적 합계** | - | 17526584 | 16.71 | 4579784 | **약 5.85MiB** | - |
| ort 정적(download-binaries) | ort 2.0.0-rc.15 | **빌드 실패** | - | - | - | 2분41초 후 실패 |
| tract-onnx 기본 | 0.23.11 | 14665728 | 13.99 | 3070420 | 약 4.42MiB | 6분9초 |
| tract-onnx transformers 끔 | 0.23.11 | 14068224 | 13.42 | 2927284 | 약 4.28MiB | 6분10초 |
| candle-core+onnx | 0.11.1 | 3203584 | 3.06 | 603296 | 약 2.06MiB | 3분46초 |
| burn flex(텐서 연산만) | 0.22.0 | 1169920 | 1.12 | 295404 | 약 1.77MiB | 4분17초 |

\* NSIS 추정 = 08 실측 설치파일 1616338바이트 + (해당 xz − hello xz). 실제 NSIS LZMA와 xz-9는 근사치이며 실측 아님. 모델 파일 제외.
- DLL zip 내 deflate 압축분: 6178013바이트 = 5.89MiB (xz-9가 더 작음 4.27MiB).
- `onnxruntime_providers_shared.dll` 21816바이트: CUDA 등 provider DLL용, CPU 전용이면 동봉 불필요로 판단(Windows 실기 미확인).
- Cargo.lock 패키지 수: ort-dynamic 19, tract 122, candle 172, burn 673(전 플랫폼 그래프 포함이라 컴파일 수와 다름).

## ort 정적 링크 실패 — 원인 원문

```
error: ort-sys@2.0.0-rc.15: ort-sys failed to download prebuilt binaries from
`https://cdn.pyke.io/0/pyke:ort-rs/ms@1.31.0/x86_64-pc-windows-msvc+directml.tar.lzma2`: http status: 403
```

- 대조 실측: windows(+directml/무표기), linux-gnu 아티팩트 전부 403. HEAD·GET·브라우저 헤더 모두 403. crates.io·GitHub은 정상 → pyke CDN이 이 VM 접속 경로를 차단하는 것으로 판단.
- directml feature를 켜지 않아도 Windows 사전빌드는 `+directml` 변형으로 고정됨(09B 기록과 일치).
- 결론: 이 VM에서는 정적 방식 자체가 성립 안 함. lld-link/`__std_*` 링크 성패는 다운로드 이전 단계라 **미확인으로 남음**. 우회하려면 ① 사용자 PC 등 다른 경로로 tarball을 받아 `ORT_LIB_PATH` 수동 지정 ② ORT 소스 자체 빌드(무거움) 중 하나 필요. 동적 방식이 이미 성립하므로 정적 재시도 가치 낮음.
- 공급망 관점에서도 MS 공식 DLL(동적)이 pyke 사전빌드보다 깨끗함(09B 결론 유지).

## DLL 동봉 방식 (확정안)

- Cargo: `ort = { version = "=2.0.0-rc.15", default-features = false, features = ["std", "ndarray", "load-dynamic", "api-31"] }`
- 코드: `ort::init_from(exe_폴더/onnxruntime.dll)?.build()?` → `Session::builder(&env)?.commit_from_file(모델)`. DLL 누락·손상 시 패닉이 아닌 오류로 처리 가능(앱 기동 자체는 됨).
- exe import 실측(objdump): ort-dynamic.exe는 onnxruntime.dll을 import하지 않음(런타임 로드 확인). KERNEL32·VCRUNTIME140·UCRT만.
- Tauri 동봉: `bundle.resources` 또는 NSIS 커스텀 파일로 exe 옆 배치. DLL 1개(16.45MiB)만 추가.
- 버전 결합: ort rc.15 = ORT 1.31 API. DLL도 1.31.0으로 맞출 것. ort 업그레이드 시 DLL 동시 교체 필수.
- 실행 검증: 같은 코드 Linux 빌드 + 공식 linux ORT 1.31.0 + 자체 제작 67바이트 Relu 모델로 `inputs: ["X"] / outputs: 1 / exit=0` 실측. Windows 실기 실행은 미확인.

## VC 런타임 의존 — 전 방식 공통 주의

- 실측: Rust MSVC exe 전부(hello 포함) `VCRUNTIME140.dll` import. UCRT(api-ms-win-crt-*)는 Windows 10+ 내장이지만 VCRUNTIME140은 아님 → 깨끗한 PC에서는 VC++ 재배포 패키지 또는 앱 폴더 동봉 필요. 이는 08 기준선부터 있던 문제.
- `onnxruntime.dll` import 실측: `MSVCP140.dll, MSVCP140_1.dll, VCRUNTIME140.dll, VCRUNTIME140_1.dll` + 시스템 DLL(dxgi 등). 즉 ort 동적 방식은 MSVCP140 계열까지 동봉/설치 필요.
- 앱 exe 쪽은 `RUSTFLAGS="-C target-feature=+crt-static"`로 제거 가능 실측: hello 130048→231936바이트(+101888), import가 KERNEL32·api-ms-win-core-synch·ntdll만 남음. 단 onnxruntime.dll 자체 의존은 그대로라 ort 방식에선 동봉이 어차피 필요. tract/candle/burn + crt-static이면 비시스템 DLL 0개 달성 가능.
- 동봉할 VC 런타임 DLL 4종의 크기 합계는 미확인(수백KB~1MB급으로 추정되나 실측 안 함). 재배포 조건은 MS 약관상 앱 로컬 동봉 허용 범위를 배포 전 확인 필요. (2026-12-19 정정: 공식 vc_redist 동봉 배포도 재배포라 Visual Studio 라이선스 자격이 필요하며 대안이 아니고, 자격 미확인 시 VC 런타임 포함 설치파일 공개 배포는 보류.)

## 순수 Rust 대안 비교 (실측 반영)

| 항목 | ort load-dynamic | tract 0.23.11 | candle 0.11.1 | burn 0.22.0 flex |
|---|---|---|---|---|
| 교차빌드 | 성공 14초 | 성공 6분9초 | 성공 3분46초 | 성공 4분17초 |
| 배포물(모델 제외) | exe 0.26 + DLL 16.45MiB | 단일 exe 13.99MiB | 단일 exe 3.06MiB | 단일 exe 1.12MiB* |
| NSIS 추정 증가 | +4.31MiB | +2.87MiB | +0.52MiB | +0.23MiB |
| ONNX 호환 | 공식 런타임, 최상 | ~85%, 구조적 미지원 연산자 존재(09B) | 부분집합, 미지원 시 오류(09B) | 런타임 파서 없음. burn-onnx가 빌드 시 코드 생성, 모델 교체=재빌드 |
| 빌드 전제 | 없음 | 없음 | **protoc 필수**(prost-build). 이 VM엔 없어 protoc 29.3 수동 설치 후 성공 | 없음(단 burn-onnx 경로는 미검증) |
| 비고 | 모델 교체 자유, 양자화 그대로 | 09B 추정 "수 MB"보다 큼. transformers 끄면 13.42MiB로 소폭 감소 | candle-onnx가 candle-nn까지 끌어옴 | NdArray 백엔드 폐기(deprecated 경고 원문 확인), flex가 후계. *텐서 연산만 측정한 하한값 |

- burn 수치는 ONNX 로더가 없는 상태라 직접 비교 불가. burn-onnx 코드 생성 모델을 얹으면 가중치+생성 코드만큼 증가(미확인). 모델 고정·재빌드 허용일 때만 후보.
- candle은 크기가 가장 매력적이나 ONNX 부분집합 한계(09B)와 protoc 전제가 남음. 임베딩 모델 1종 고정 + 해당 모델 통과 실측이 전제.
- tract는 단일 exe 이점이 있으나 13.99MiB로 ort 합계(16.71MiB)와 큰 차이 없고 호환성은 아래. 09B의 "크기 최우선 시 재검토" 전제가 실측으로 약해짐.

## 결론

1. **채택: ort load-dynamic + MS 공식 onnxruntime.dll 1.31.0 동봉 + CPU EP.** 교차빌드 14초, NSIS 총 약 5.85MiB(모델 제외) 추정, 모델 교체 자유.
2. ort 정적은 이 VM에서 CDN 403으로 불가 확정. 재시도하지 않음(동일 원인 반복 확인).
3. 배포 전 필수 확인: Windows 실기 실행, VC 런타임 동봉 4종 크기·재배포 조건, NSIS 실측 증가분, 대상 임베딩 모델 추론 속도·메모리.
4. 미확인: Windows 실기 전부, 정적 링크 성패, burn-onnx 경로 크기·protoc 필요 여부, providers_shared.dll 생략 가능 여부(실기).

## 재현

```bash
export RUSTUP_HOME=<로컬 도구 경로>/rust/rustup CARGO_HOME=<로컬 도구 경로>/rust/cargo
export PATH=$CARGO_HOME/bin:$PATH TMPDIR=<로컬 도구 경로>/rust/tmp
export PROTOC=<로컬 도구 경로>/rust/tmp/protoc/bin/protoc   # candle만 필요
cd <로컬 도구 경로>/rust/spike/ort-spike/ort-dynamic
cargo xwin build --release --target x86_64-pc-windows-msvc
# DLL: https://github.com/microsoft/onnxruntime/releases/download/v1.31.0/onnxruntime-win-x64-1.31.0.zip
```
스파이크 소스: `<로컬 도구 경로>/rust/spike/ort-spike/` (ort-dynamic, ort-static, tract-min, tract-min-nt, candle-min, burn-min, tiny.onnx, 빌드 로그 각 `*-build.log`)
