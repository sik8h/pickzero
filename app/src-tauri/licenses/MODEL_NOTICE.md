# 임베딩 모델·런타임 고지 (0.6.7)

PickZero의 분야 분류 3층은 아래 트랜스포머 임베딩 모델을 동봉합니다.

- 모델: ibm-granite/granite-embedding-97m-multilingual-r2
- 출처: https://huggingface.co/ibm-granite/granite-embedding-97m-multilingual-r2
- 라이선스: Apache License 2.0 (원문: 같은 폴더의 Apache-2.0.txt와
  GRANITE_MODEL_LICENSE.txt)
- 동봉 파일(설치 폴더 `model/`):
  - `model_quint8_avx2.onnx` 98,247,878바이트
    SHA-256 a6022dd8220ea6f6595562a1328ee216f4a94faa55362f2f4747c80f1e78772e
    (공식 저장소 `onnx/model_quint8_avx2.onnx` 원본 그대로, 무수정)
  - `tokenizer.json` 25,301,672바이트
    SHA-256 4f2842d568e2724370aec203652a42ac783c7937f8347a1a2cc7506d71f1582f
    (공식 저장소 원본 그대로, 무수정)
  - `prototype_embeddings.bin` 1,207,432바이트(프로토타입 임베딩+선형 프로브 구간)
    SHA-256 4c49261f8b86f4d68fb02b6449dca3be836edc91c973135e8260289f4deabb55
    (PickZero 분야 예시문장 762개의 임베딩 사전계산본)
- 풀링: 공식 `1_Pooling/config.json`대로 CLS 토큰, L2 정규화.

실행 런타임도 함께 동봉합니다(설치 폴더, exe 옆).

- `onnxruntime.dll`: Microsoft ONNX Runtime 1.31.0 공식 win-x64 빌드
  (MIT License, https://github.com/microsoft/onnxruntime;
  저작권·허가 원문은 같은 폴더의 ONNX_RUNTIME_MIT_LICENSE.txt)
  17,253,176바이트
  SHA-256 0c42dc4e278f0968fdf9ebf1b1e54a74c657a9942e70803e453c91993451cf4c
- Microsoft Visual C++ 런타임 DLL 10종(concrt140, msvcp140,
  msvcp140_1, msvcp140_2, msvcp140_atomic_wait, msvcp140_codecvt_ids,
  vccorlib140, vcruntime140, vcruntime140_1, vcruntime140_threads):
  Visual Studio 2022 CRT Redistributable x64 14.44.35112 공식 패키지에서
  앱 로컬 동봉 방식으로 포함했습니다.

VC 런타임 DLL은 오픈소스가 아니며 Microsoft 재배포 조건이 적용됩니다.
배포 주체의 Visual Studio 라이선스 보유(재배포 자격)는 확인되지
않았으며, 보유하고 있다고 주장하지 않습니다. 공개 배포 전 보유 확인이
필요합니다. 공식 vc_redist 설치 패키지를 동봉해 배포하는 것도 재배포라
같은 Visual Studio 라이선스 자격이 필요하며, 자격 확인을 대신하는
대안이 아닙니다. 자격이 확인되지 않는 동안 VC 런타임을 포함한
설치파일의 공개 배포는 보류합니다. 조건과 그 밖의 제3자 고지(모델·ONNX Runtime·Rust 크레이트·
아이콘)는 같은 폴더의 THIRD_PARTY_NOTICES.md를 참조하세요. PickZero 자체 코드는
MIT License(같은 폴더 LICENSE-MIT.txt)입니다.
