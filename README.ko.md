# Mirage Prism

[English](README.md) | 한국어

순수 Rust와 Direct3D 11로 작성된 독립 실행형 **파이널 판타지 XIV(FFXIV)** 하우징 시뮬레이터·레이아웃 에디터입니다. **ReMakePlace / ReMakePlacePlugin** JSON 프리셋과 왕복 호환됩니다.

<!--
![Mirage Prism — 실내/실외 하우징 에디터](assets/screenshots/preview.png)
-->

## 주요 기능

- **실시간 Direct3D 11 FFXIV 렌더링**: 로컬 FFXIV 7.x `sqpack` 데이터를 읽기 전용으로 불러와 PBR 셰이딩, 태양/로컬 그림자, 점광원·스포트라이트, GTAO, 실시간 반사(SSR), 글레어(Bloom), 네이티브 AVFX 파티클, 가구/문 애니메이션, 에오르제아 시간·날씨·조도 변화를 표현합니다.
- **실내·실외 통합 편집**: 소형·중형·대형 주택과 아파트·부대 개인실을 지원하며, 층별 벽지·바닥·천장 조명·창문·출입문, 내장 스타일(리노베이션), 개별/일체형 외벽, 초원·평지 스튜디오 및 실제 주거 구역 번지 환경을 전환할 수 있습니다.
- **정밀 배치 및 레이아웃 도구**: 기즈모 이동·회전, 그리드·각도·바닥·벽면 자동 스냅(전역 토글 지원), 다중 선택, 그룹화, 정렬·균등 분배·대칭, 조합 가구 디자인 저장/불러오기, 배치 규칙 검사, 쇼핑 리스트(CSV / Markdown) 내보내기를 제공합니다.
- **특수 가구·상호작용 지원**: 가구 염색, 칸막이 벽지·그림 액자·꽃병·어탁, 수조(테두리·수질·물고기), 고용 NPC, 상호작용 스위치, 문 여닫기 상태를 편집할 수 있습니다.
- **ReMakePlace / ReMakePlacePlugin 호환**: MakePlace / ReMakePlace JSON 레이아웃 왕복 불러오기·저장(인게임 플러그인 편집 결과 반영 포함)과 ReMakePlace 조합 가구 가져오기를 지원합니다.
- **다국어 지원**: 한국어·영어·일본어 UI를 지원하며, 다른 지역 FFXIV 클라이언트를 추가 연결해 타 언어 가구·염료 이름으로도 검색할 수 있습니다.

## 실행 환경 및 빠른 시작

### 실행 환경

- **운영체제**: Windows 10 / 11 (x64)
- **GPU**: Direct3D 11 지원 그래픽 카드
- **게임 데이터**: 로컬 **FINAL FANTASY XIV 7.x (황금의 유산)** 이상 설치본
  - Mirage Prism은 저작권이 있는 게임 파일을 포함하거나 재배포하지 않으며, `sqpack/`을 읽기 전용으로만 참조하고 게임 클라이언트에 인젝션하거나 메모리를 변조하지 않습니다.

### 시작하기

1. **GitHub Releases**에서 최신 배포본 압축 파일을 받아 원하는 폴더에 풉니다.
2. `mirage-prism.exe`를 실행한 뒤 초기 설정에서 FFXIV 설치 경로(`game/` 또는 상위 설치 폴더)를 지정합니다.
3. 프리셋을 불러오거나 빈 하우스에서 배치를 시작합니다.

### ReMakePlacePlugin 연동 흐름

- **Mirage Prism → 인게임**: Mirage Prism에서 레이아웃을 JSON으로 저장·내보낸 뒤 `ReMakePlacePlugin`의 `ImportLayout`으로 불러옵니다.
- **인게임 → Mirage Prism**: 인게임에서 배치를 수정하고 `ReMakePlacePlugin`에서 `ExportLayout`으로 저장한 뒤 Mirage Prism에서 다시 열면, 위치·회전·내외장재·크기·염색·재질·문 여닫기 변경 사항이 그대로 반영됩니다.

## 소스 코드 빌드

### 사전 준비

- Windows x64 환경 및 Rust 툴체인 (`edition = 2024`)

### 빌드 및 실행

```powershell
# 릴리즈 바이너리 빌드 (GUI 서브시스템)
cargo build --release

# 에디터 창 실행
.\target\release\mirage-prism.exe

# 특정 프리셋 바로 열기 / 오프스크린 스크린샷 촬영
.\target\release\mirage-prism.exe --preset presets\sample.json
.\target\release\mirage-prism.exe --size 1280x720 --screenshot capture.png
```

자주 쓰는 CLI 옵션(전체 목록은 `--help`):

- `--game <path>`: `sqpack/`을 포함한 FFXIV 게임 디렉터리 지정
- `--preset <id_or_path>`: 프리셋 ID 또는 MakePlace/Mirage JSON 경로 지정
- `--presets-dir <path>`: 프리셋 디렉터리 재정의 (기본값: `<exe_dir>/presets`)
- `--size <WxH>`: 창·렌더 해상도 지정 (기본값: `1280x720`)
- `--screenshot <png>`: 오프스크린 렌더링 후 PNG 저장하고 종료
- `--benchmark <N>`: 동기화된 오프스크린 `N`프레임 측정 후 타이밍 리포트 출력
- `-h`, `--help`: 전체 CLI 옵션 표시

### 워크스페이스 구조

| 크레이트 | 경로 | 역할 |
|---|---|---|
| `ffxiv-assets` | `crates/ffxiv-assets/` | CPU 전용 SqPack, Excel, 셰이더, 환경, VFX, 캐릭터 에셋 파서 |
| `ffxiv-scene` | `crates/ffxiv-scene/` | CPU 전용 씬 IR, SGB 타임라인·컨트롤러, 충돌, 카메라/렌더 DTO |
| `ffxiv-renderer` | `crates/ffxiv-renderer/` | Direct3D 11 디퍼드, GTAO, SSR, 그림자, VFX, 후처리 렌더러 |
| `mirage-housing` | `crates/mirage-housing/` | 하우징 카탈로그, 에디터 커널, SQLite 리더, MakePlace/RMP 코덱, 설정·다국어 |
| `mirage-ui` | `crates/mirage-ui/` | 순수 `egui` HUD, 패널, 드로어, 테마, 아이콘 아틀라스 |
| `mirage-prism` | `src/` | Win32 창/D3D11 호스트, CLI 진입점, 오버레이 연동, 라이브 브리지 |

### 검증 게이트

```powershell
# 빠른 검증 (포맷, 소스 가드레일, dev clippy, 게임/DB 불필요 로직·임시 SQLite 테스트)
.\scripts\check.ps1 -Mode quick

# 전체 릴리즈 게이트 (전체 clippy 매트릭스, 로컬 에셋 포함 전체/릴리즈 테스트, 릴리즈 PE 감사)
.\scripts\check.ps1 -Mode full
```

## 진단 로그 및 버그 제보

실행 파일 옆 `logs/` 폴더에 진단 로그를 저장합니다(쓰기 권한이 없으면 `%LOCALAPPDATA%\Mirage Prism\logs`에 저장).

- `MIRAGE_PRISM_LOG_DIR` 환경 변수로 로그 폴더를 바꿀 수 있습니다.
- 설정 화면 또는 `MIRAGE_PRISM_LOG=warn,mirage_prism=debug` 환경 변수로 로그 수준을 조절할 수 있습니다.
- 버그 제보 시 `mirage-prism-fatal-…` 또는 `mirage-prism-panic-…` 파일과 같은 세션 ID를 공유하는 분할 로그 파일을 함께 첨부해 주세요.

## 크레딧 및 서드파티 라이선스

Mirage Prism은 아래 오픈소스 라이브러리를 직접 사용합니다.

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

### 생태계 감사의 글

- JSON 레이아웃 및 커스텀 디자인 포맷 상호운용성을 제공한 **ReMakePlace / ReMakePlacePlugin** 및 원작 **MakePlace**에 감사드립니다.
- 클라이언트 데이터 구조 참고 자료가 된 **FFXIVClientStructs** 및 FFXIV 오픈소스 커뮤니티에 감사드립니다.

## 라이선스 및 면책 고지

### 라이선스

Mirage Prism은 유일한 카피레프트 의존성으로 [Physis](https://github.com/redstrate/Physis)(`GPL-3.0-or-later`)를 링크하며, 이에 맞춰 GPLv3 호환 라이선스(`GPL-3.0-or-later` 또는 `AGPL-3.0-or-later`)로 배포될 예정입니다. 공개 릴리즈 전 루트 `LICENSE` 파일을 확정해 추가할 예정입니다.

### 면책 고지

`FINAL FANTASY XIV © SQUARE ENIX`

Mirage Prism은 독립적인 비공식 오프라인 하우징 시뮬레이터·에디터이며 Square Enix Co., Ltd.와 제휴하거나 보증을 받지 않았습니다. 본 저장소와 릴리즈에는 저작권이 있는 게임 에셋이 포함되지 않으며, 기본 릴리즈 빌드는 사용자가 보유한 로컬 파일만 읽고 실행 중인 게임 프로세스에 접근하거나 이를 수정하지 않습니다.
