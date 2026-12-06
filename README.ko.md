<div align="center">

# Mirage Prism

[English](README.md) | 한국어 | [日本語](README.ja.md)

FFXIV 인게임 하우징 표현을 최대한 그대로 재현하는 것을 목표로 한 독립 실행형 하우징 시뮬레이터 / 에디터입니다.

[![Download Latest Release](https://img.shields.io/badge/Download-Latest_Release-2ea44f?style=for-the-badge&logo=github)](../../releases/latest)

[![License: GPL-3.0-or-later](https://img.shields.io/badge/License-GPL--3.0--or--later-blue?style=flat-square)](LICENSE)
[![Build](../../actions/workflows/ci.yml/badge.svg)](../../actions/workflows/ci.yml)
[![Support on Ko-fi](https://img.shields.io/badge/Ko--fi-Support-FF5E5B?style=flat-square&logo=ko-fi&logoColor=white)](https://ko-fi.com/blooowfish)

</div>

| FFXIV | Mirage Prism |
| :---: | :---: |
| ![FFXIV](assets/preview/01-pond-game.webp) | ![Mirage Prism](assets/preview/01-pond-app.webp) |

<p align="center"><a href="PREVIEW.md">더 많은 비교 스크린샷 보기 →</a></p>

## 소개

Mirage Prism은 사용자가 보유한 클라이언트 데이터를 사용해 인게임에 가까운 하우징 화면을 오프라인에서 미리 보고 설계할 수 있도록 만든 하우징 툴입니다.

- **FFXIV 인게임 표현 재현**: 로컬 클라이언트 데이터를 기반으로 인게임에 가까운 조명, 그림자, 이펙트, 날씨와 시간대, 가구 및 문 애니메이션을 재현합니다.
- **실내 및 실외 통합 편집**: 소형, 중형, 대형 주택과 아파트, 부대 개인실, 내장재 및 외장재, 리노베이션 스타일, 마당과 주거 구역 배경까지 한 곳에서 꾸밀 수 있습니다.
- **배치 도구 및 특수 가구 지원**: 기즈모, 스냅(벽면 자동 부착 전역 토글 포함), 그룹화, 정렬, 조합 가구, 배치 규칙 검사, 쇼핑 리스트(**FFXIV Teamcraft** 바로 열기 · HTML/TXT 체크리스트)와 더불어 염색, 벽지 및 액자, 수조, 고용 NPC, 스위치, 문 여닫기 상태를 편집할 수 있습니다.
- **`ReMakePlacePlugin` 중심 연동**: 인게임 **ReMakePlacePlugin**으로 의도한 배치 그대로 적용하고 다시 불러오는 왕복 호환성에 중점을 두었습니다.
- **다국어 지원**: 한국어, 영어, 일본어 UI를 지원하며, 다른 지역 클라이언트 폴더를 추가해 타 언어 가구와 염료 이름으로도 검색할 수 있습니다.

## 실행 환경 및 빠른 시작

### 실행 환경

- **운영체제**: Windows 10 / 11 (x64)
- **게임 데이터**: 로컬 **FINAL FANTASY XIV 7.x (황금의 유산)** 이상 설치본
  - Mirage Prism은 저작권이 있는 게임 파일을 포함하거나 재배포하지 않으며, 로컬 파일을 읽기 전용으로만 읽고 게임 클라이언트에 인젝션하거나 메모리를 변조하지 않습니다.
  - **7.58h1(2026.11.25.0000.0000)** 에서 테스트되었습니다.

### 시작하기

1. [**GitHub Releases**](../../releases/latest)에서 최신 배포본 압축 파일을 받아 원하는 폴더에 풉니다.
2. `mirage-prism.exe`를 실행하고 초기 설정에서 FFXIV 설치 경로(`game/` 또는 상위 설치 폴더)를 지정합니다.
3. 프리셋을 열거나 빈 하우스에서 배치를 시작합니다.

### `ReMakePlace` 호환 범위

Mirage Prism은 **`ReMakePlacePlugin`**과의 높은 호환성(앱에서 보이는 대로 인게임에 배치되고, 인게임에서 수정 후 내보낸 레이아웃을 그대로 다시 읽는 것)을 핵심 목표로 합니다. **ReMakePlace 데스크톱 앱**과의 1:1 기능 및 표현 일치까지는 목표로 하지 않으며, 공유 JSON 포맷과 커스텀 디자인 불러오기 수준에서 최선 호환을 유지합니다.

- **Mirage Prism → 인게임**: Mirage Prism에서 레이아웃 JSON을 저장하거나 내보낸 뒤 `ReMakePlacePlugin`의 `ImportLayout`으로 불러옵니다.
- **인게임 → Mirage Prism**: 인게임에서 수정한 뒤 `ReMakePlacePlugin`의 `ExportLayout`으로 저장해 Mirage Prism에서 다시 열면 위치, 회전, 내외장재, 크기, 염색, 재질, 문 여닫기 변경 사항이 자동으로 반영됩니다.

## 소스 코드 빌드

### 사전 준비

- Windows x64 환경 및 Rust 툴체인 (`edition = 2024`)

```powershell
# 릴리즈 바이너리 빌드
cargo build --release

# 실행
.\target\release\mirage-prism.exe
```

### 워크스페이스 구조

| 크레이트 | 경로 | 역할 |
|---|---|---|
| `ffxiv-assets` | `crates/ffxiv-assets/` | CPU 전용 SqPack, Excel, 셰이더, 환경, VFX, 캐릭터 에셋 파서 |
| `ffxiv-scene` | `crates/ffxiv-scene/` | CPU 전용 씬 IR, SGB 타임라인 및 컨트롤러, 충돌, 카메라/렌더 DTO |
| `ffxiv-renderer` | `crates/ffxiv-renderer/` | Direct3D 11 디퍼드, GTAO, SSR, 그림자, VFX, 후처리 렌더러 |
| `mirage-housing` | `crates/mirage-housing/` | 하우징 카탈로그, 에디터 커널, SQLite 리더, MakePlace/RMP 코덱, 설정 및 다국어 |
| `mirage-ui` | `crates/mirage-ui/` | 순수 `egui` HUD, 패널, 드로어, 테마, 아이콘 아틀라스 |
| `mirage-prism` | `src/` | Win32 창/D3D11 호스트, 런처, 오버레이 연동, 라이브 브리지 |

### 검증 게이트

```powershell
# 빠른 검증 (포맷, 소스 가드레일, dev clippy, 게임/DB 불필요 로직 및 임시 SQLite 테스트)
.\scripts\check.ps1 -Mode quick

# 전체 릴리즈 게이트 (전체 clippy 매트릭스, 로컬 에셋 포함 전체 및 릴리즈 테스트, 릴리즈 PE 감사)
.\scripts\check.ps1 -Mode full
```

## 포터블 데이터, 로그 및 셰이더 캐시

Mirage Prism이 생성하는 모든 사용자 데이터와 캐시는 `mirage-prism.exe` 옆 `data/` 폴더 하나에 모아 저장합니다(실행 파일 폴더에 쓰기 권한이 없으면 `%LOCALAPPDATA%\Mirage Prism\`에 저장).

- `data/settings.json` — 앱 및 그래픽·디스플레이 설정
- `data/presets/` — 저장된 하우징 프리셋, 커스텀 디자인(`designs/`), 자동저장(`autosave/`), 휴지통(`trash/`)
- `data/captures/` — 뷰포트 스크린샷
- `data/logs/` — 진단 로그 (`MIRAGE_PRISM_LOG_DIR`로 경로 변경, `MIRAGE_PRISM_LOG=warn,mirage_prism=debug`로 수준 변경)
- `data/cache/shaders/` — 컴파일된 내장 HLSL DXBC 셰이더 캐시 (총용량 `64 MiB` 초과 시 자동 정리)

- `MIRAGE_PRISM_DATA_DIR` 환경 변수로 `data/` 기본 경로를, `MIRAGE_PRISM_PRESETS_DIR`로 프리셋 경로를 바꿀 수 있습니다.
- **옵션 → 인터페이스 → 진단 및 캐시**에서 로그·셰이더 캐시 폴더를 열거나 캐시를 비울 수 있으며, `data/cache/shaders/` 폴더를 직접 지워도 다음 실행이나 로드 시 자동으로 다시 생성됩니다.
- 버그 제보 시 `mirage-prism-fatal-…` 또는 `mirage-prism-panic-…` 파일과 같은 세션 ID를 공유하는 분할 로그 파일을 함께 첨부해 주세요.

## 크레딧 및 서드파티 라이선스

Mirage Prism은 아래 오픈소스 라이브러리를 기반으로 작성되었습니다.

| 프로젝트 | 저작자 / 업스트림 | 라이선스 | 역할 |
|---|---|---|---|
| [Physis](https://github.com/redstrate/Physis) | Joshua Goins (`redstrate`) | `GPL-3.0-or-later` | FFXIV SqPack 및 바이너리 포맷 파싱 |
| [egui](https://github.com/emilk/egui) (`epaint_default_fonts`) | Emil Ernerfeldt & contributors | `MIT OR Apache-2.0` (내장 폰트: `OFL-1.1`, `Ubuntu-font-1.0`) | Immediate-mode GUI 프레임워크 |
| [windows-rs](https://github.com/microsoft/windows-rs) (`windows`, `windows-version`) | Microsoft | `MIT OR Apache-2.0` | Win32 및 Direct3D 11 바인딩 |
| [glam](https://github.com/bitshifter/glam-rs) | Cameron Hart (`bitshifter`) | `MIT OR Apache-2.0` | 3D 선형대수 연산 |
| [libsqlite3-sys](https://github.com/rusqlite/rusqlite) | rusqlite contributors | `MIT` (번들 SQLite: Public Domain) | 읽기 전용 SQLite 바인딩 |
| [serde](https://github.com/serde-rs/serde) & [serde_json](https://github.com/serde-rs/json) | Erick Tryzelaar & David Tolnay | `MIT OR Apache-2.0` | 직렬화 및 MakePlace JSON 코덱 |
| [bytemuck](https://github.com/Lokathor/bytemuck) | Daniel Campbell (`Lokathor`) | `Zlib OR Apache-2.0 OR MIT` | GPU 상수/정점 버퍼 캐스팅 |
| [png](https://github.com/image-rs/image-png) | image-rs contributors | `MIT OR Apache-2.0` | PNG 스크린샷 인코딩 |
| [tracing](https://github.com/tokio-rs/tracing) & `tracing-subscriber` | Tokio contributors | `MIT` | 구조화 진단 로깅 |
| [anyhow](https://github.com/dtolnay/anyhow) | David Tolnay | `MIT OR Apache-2.0` | 오류 컨텍스트 및 리포팅 |
| [half](https://github.com/VoidStarKat/half-rs) | Kathryn Long | `MIT OR Apache-2.0` | IEEE 754 `f16` 변환 |
| [sha2](https://github.com/RustCrypto/hashes) | RustCrypto contributors | `MIT OR Apache-2.0` | SHA-256 체크섬 검증 |
| [unicode-normalization](https://github.com/unicode-rs/unicode-normalization) | unicode-rs contributors | `(MIT OR Apache-2.0) AND Unicode-3.0` | 유니코드 텍스트 정규화 |
| [zlib-rs](https://github.com/trifectatechfoundation/zlib-rs) | Trifecta Tech Foundation | `Zlib` | SqPack 블록 병렬 압축 해제 |

### 감사의 글

- **MakePlace / ReMakePlace 및 ReMakePlacePlugin** — FFXIV 하우징 시뮬레이션 생태계를 개척해 주시고, 인게임 배치 연동을 위해 호환 대상으로 삼은 JSON 레이아웃 포맷을 설계하고 유지해 주신 데 감사드립니다.
- **FFXIVClientStructs** 및 FFXIV 오픈소스 커뮤니티 — 클라이언트 데이터 구조 연구와 포맷 문서화에 감사드립니다.
- [**FFXIV Teamcraft**](https://ffxivteamcraft.com/) — 커뮤니티 제작·쇼핑 리스트 생태계와 원클릭 쇼핑 리스트 연동을 지원하는 `/import` 형식을 제공해 주신 데 감사드립니다.

### 후원

Mirage Prism은 기능 제한 없는 무료 오픈소스 프로젝트입니다. 하우징 작업에 도움이 되었다면 [Ko-fi](https://ko-fi.com/blooowfish)에서 커피 한 잔으로 개발을 응원해 주실 수 있습니다.

## 라이선스 및 면책 고지

### 라이선스

Mirage Prism은 유일한 카피레프트 의존성인 [Physis](https://github.com/redstrate/Physis)(`GPL-3.0-or-later`)에 맞춰 **GNU General Public License v3.0 이상**(`GPL-3.0-or-later`)으로 배포됩니다. 전문은 [LICENSE](LICENSE)를 참고하세요.

### 면책 고지

`FINAL FANTASY XIV © SQUARE ENIX`

Mirage Prism은 독립적인 비공식 오프라인 하우징 시뮬레이터 및 에디터이며 Square Enix Co., Ltd.와 제휴하거나 보증을 받지 않았습니다. 본 저장소와 릴리즈에는 저작권이 있는 게임 에셋이 포함되지 않으며, 기본 릴리즈 빌드는 사용자가 보유한 로컬 파일만 읽고 실행 중인 게임 프로세스에 접근하거나 이를 수정하지 않습니다.
