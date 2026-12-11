<p align="center">
  <img src="../assets/hero-ko.png" alt="PecoFence — 더 차분한 바탕 화면. 모든 것이 손닿는 곳에. 유리 배경의 실제 바탕 화면 펜스 세 개." width="1280">
</p>

https://github.com/user-attachments/assets/6320cf28-a791-4720-9659-b4575df021a0

<p align="center">
  <strong>Windows 11을 위한 무료 오픈 소스 Stardock Fences 대안.</strong><br>
  파일을 유리 패널에 정리하고, 단축키 하나로 어떤 앱 위에든 불러오세요.
</p>

<p align="center">
  <a href="#pecofence-시작하기"><strong>PecoFence 시작하기 →</strong></a>
  &nbsp;·&nbsp; <a href="#실제-동작-보기">실제 동작 보기</a>
  &nbsp;·&nbsp; <a href="../README.md">문서</a>
</p>

<p align="center">
  <a href="../../README.md">English</a>
  &nbsp;·&nbsp; <a href="README.zh-CN.md">简体中文</a>
  &nbsp;·&nbsp; <a href="README.zh-TW.md">繁體中文</a>
  &nbsp;·&nbsp; <a href="README.ja.md">日本語</a>
  &nbsp;·&nbsp; <strong>한국어</strong>
  &nbsp;·&nbsp; <a href="README.de.md">Deutsch</a>
  &nbsp;·&nbsp; <a href="README.fr.md">Français</a>
  &nbsp;·&nbsp; <a href="README.es.md">Español</a>
  &nbsp;·&nbsp; <a href="README.pt-BR.md">Português (Brasil)</a>
  &nbsp;·&nbsp; <a href="README.ru.md">Русский</a>
</p>

---

## 모든 것에 제자리를

진행 중인 프로젝트, 방금 찍은 스크린샷, 나중에 읽을 자료—각자의 펜스에 담아
내가 일하는 방식대로 배치하세요. PecoFence는 바탕 화면이 다시 쓸모 있어질 만큼의
구조만 딱 더해 줍니다.

| **프로젝트별로 묶기** | **폴더를 가까이에** | **공간 비우기** |
| :--- | :--- | :--- |
| 프로젝트마다 펜스를 만들고, 끌어서 옮기고 크기를 조절하고 맞춤으로 딱 맞게 정렬하세요. | 실제 폴더를 바탕 화면 위에 그대로 올려 두세요. 하위 폴더를 탐색할 수 있고, 변경 사항은 바로 반영됩니다. | 바탕 화면을 두 번 클릭하면 펜스가 모두 숨겨지고, 다시 두 번 클릭하면 돌아옵니다. |

## 실제 동작 보기

### 창은 하나, 작업 공간은 여러 개

관련 있는 펜스를 탭으로 묶어 두세요. 클릭 한 번으로 Work에서 Art로 넘어가고,
더 넓게 쓰고 싶을 때는 탭을 끌어내어 독립된 펜스로 만들 수 있습니다.

![Work와 Art 탭 사이를 전환한 뒤, 탭을 끌어내어 독립된 펜스로 분리하는 모습.](../assets/tabs.gif)

### 바탕 화면이 단축키 하나 거리에

**Ctrl + Alt + 스페이스**를 누르면 현재 앱 위로 펜스가 떠오릅니다.
필요한 것을 집어 든 뒤 **Esc**를 누르면 하던 일로 돌아갑니다.

![미리 보기로 펜스를 앱 위에 띄우고, Esc를 눌러 앱으로 돌아가는 모습.](../assets/peek.gif)

<sub>데모 파일과 Fluent 테마로 PecoFence에서 직접 녹화했습니다. GIF는 자동으로 반복 재생됩니다.</sub>

## 작은 디테일이 매일을 편하게

| 경험 | 이렇게 달라집니다 |
| :--- | :--- |
| **정리는 덜** | 파일 유형, 확장자, 이름, 와일드카드, 바로 가기 대상, 시간과 크기로 규칙을 정해 두면 새 파일이 알아서 제 펜스를 찾아갑니다. |
| **바탕 화면에 어울리는 유리** | Fluent와 Liquid Glass 테마, 밝게/어둡게 모드, 펜스별 색조와 불투명도, 아이콘 색조. |
| **익숙한 파일 다루기** | 파일 탐색기 우클릭 메뉴, 끌어서 놓기, 복사/붙여넣기, 다중 선택, 썸네일, 아이콘/목록/자세히 보기. |
| **필요할 때는 공간을** | 펜스를 제목만 남기고 접어 두고, 마우스를 올리면 펼치세요. 마음에 드는 배치는 잠가 둘 수 있습니다. |
| **되돌아갈 길** | 배치 스냅샷, 매일 자동 백업, 설정 내보내기 / 가져오기, 디스플레이 간 펜스 교환. |
| **네이티브 설정** | 설정 화면은 Reactor가 호스팅하는 네이티브 WinUI 3이며 5개 작업 페이지와 13가지 규칙 조건 양식을 구현했습니다. 닫기/다시 열기를 포함한 headless 테스트와 합성 WinUI 둘러보기는 통과했지만, 기능 동등성이나 릴리스 승인이 완료된 것은 아닙니다. 선택한 배포 방식은 자체 포함 Windows App SDK Runtime 2.5.1을 포함해 별도 설치가 필요 없고 WebView2를 제외합니다(최종 패키지 확인은 미완료). 런타임은 배포 및 리소스 비용을 늘립니다. 크기나 시작 시간 개선을 주장하지 않습니다. |

자동 정리 규칙은 파일을 원래 위치에 그대로 둡니다. 직접 파일을 옮길 때는
파일 탐색기에서처럼 실제 파일이 이동합니다.

[전체 기능 목록 보기 →](../FEATURES.md)

## 내 언어로

**한국어 · English · 简体中文 · 繁體中文 · 日本語**  
**Deutsch · Français · Español · Português (Brasil) · Русский**

인터페이스 10개 언어가 모두 내장되어 오프라인에서도 동작합니다. 파일 이름과 직접 지은 이름은 그대로 유지됩니다.
네이티브 Settings의 언어 선택과 현지화된 양식은 구현했습니다. 시각적 표시, 접근성 및 전체 언어/DPI 조합 승인은 계속 필요합니다.

## PecoFence 시작하기

이 버전은 [Tinnci/PecoFence](https://github.com/Tinnci/PecoFence)에서 독립적으로 유지 관리하는 버전입니다.
이 버전의 Microsoft Store 및 winget 배포 채널은 설정되어 있지 않으며, 아직 릴리스가 게시되지 않았습니다.
사용 가능한 빌드는 이 저장소의 [Releases](https://github.com/Tinnci/PecoFence/releases) 또는
[CI 아티팩트](https://github.com/Tinnci/PecoFence/actions)에서 확인하거나, 아래 안내에 따라 소스에서 빌드하세요.

1. 포터블 빌드가 제공되면 이 저장소의 Releases 또는 CI 아티팩트에서 `pecofence-<버전>-x64.zip`을 다운로드합니다.
2. **ZIP 전체**를 한 폴더에 풀고 `pecofence.exe`를 실행합니다.
3. 이제 정리를 시작하세요. 설정을 열거나 종료하려면 트레이 아이콘을 오른쪽 클릭하면 됩니다.

**Windows 11 x64 · 포터블 ZIP · 계정 불필요 · Apache 2.0 라이선스**

처음 실행하면 선택한 언어로 프로그램, 폴더, 파일 및 문서, 바탕 화면 펜스가 만들어집니다.
종료하면 Windows 바탕 화면 아이콘이 다시 표시됩니다.

<details>
<summary><strong>요구 사항, 설정 위치, 알아 두면 좋은 점</strong></summary>

- Windows 11 22H2 이상을 대상으로 합니다. 네이티브 테스트는 대부분 25H2에서 진행했으며,
  이전 버전과 다중 디스플레이 하드웨어 조합에 대한 전체 검증은 아직 진행 중입니다.
- 설정 화면에는 Reactor/WinUI 3 네이티브 작업 페이지 5개가 있습니다. 닫기/다시 열기를 포함한 headless
  테스트와 합성 WinUI 둘러보기는 통과했지만, 기능 동등성이나 릴리스 승인을 뜻하지 않습니다.
  키보드, UI Automation/Narrator, 고대비, 텍스트 확대, 10개 언어 각각의 100%/150%/200% DPI와
  깨끗한 시스템 검증은 릴리스 승인에 필수입니다. 최종 패키지, import, 프로세스를 검사해 자체 포함
  Windows App SDK Runtime과 WebView2 구성 요소를 확인해야 합니다. Full Windows CI의 EXE 상한은
  15 MiB(15,728,640바이트)입니다. 최종 측정은 미기록이며 시작/메모리 개선을 주장하지 않습니다.
- 바탕 화면 아이콘 복구를 위해 `pecofence-watchdog.exe`를 앱 옆에 두세요.
- 설정은 `%APPDATA%\PecoFence\workspace.v2.json`에 저장됩니다. `--portable`로 실행하면
  실행 파일 옆의 `config` 폴더에 보관합니다.
- 새 형식은 이전 설정을 가져오거나 마이그레이션하지 않습니다.
  기존 파일은 보존됩니다. 새 작업 공간을 만들거나 지원되는 문서를 가져오세요.
  [업그레이드 안내](../UPGRADING.md)를 참고하세요.
- 유리 효과는 정적 바탕 화면 배경을 사용합니다. 다른 앱 창이나 동영상 배경 화면은
  굴절하지 않습니다.
- Windows 자체 대화 상자와 타사 파일 탐색기 메뉴 항목은 Windows 언어를 따릅니다.
- 포터블 빌드는 코드 서명이 되어 있지 않습니다. 첫 실행 때 Windows SmartScreen이 나타나면 빌드 출처를 신뢰하는 경우에만 **추가 정보 → 실행**을 선택하세요.

[포터블 버전 안내](../PORTABLE.md) · [언어 안내](../LOCALIZATION.md)

</details>

## 직접 빌드하고, 내 것으로

PecoFence는 Apache 2.0 라이선스로 공개되어 있습니다. 더 정확한 번역 한 줄부터 더 나은
바탕 화면 상호작용까지, 어떤 기여든 환영합니다.

[기여하기](../../CONTRIBUTING.md) · [번역 개선하기](../LOCALIZATION.md) · [개발 가이드](../DEVELOPMENT.md)

<details>
<summary><strong>소스에서 빌드하기</strong></summary>

Rust stable과 C++ 워크로드 및 Windows SDK가 포함된 Visual Studio Build Tools를 설치합니다.
Windows SDK는 개발 도구이며 패키지에 포함되는 Windows App SDK Runtime과 다릅니다.
공개 빌드는 이 저장소와 공개 레지스트리만 사용하며 `crates/spm-contracts` (0.2.0)를
포함합니다. 비공개 토큰이나 SPM 체크아웃은 필요하지 않습니다. 선택적 `Tinnci/spm`
백엔드는 비공개로 유지되며 실시간 SPM 데이터에만 필요합니다. 일반 바탕 화면 그룹의
컴파일이나 사용에는 필요하지 않고 PecoFence에 포함되어 배포되지 않습니다.
[SPM 경계](../SPM_BOUNDARY.md)를 참고하세요.

```powershell
cargo build --locked --release
```

배포용 포터블 ZIP 만들기:

```powershell
./scripts/packaging/make-portable.ps1
```

워크스페이스는 Rust 앱의 `crates/`, 번역의 `locales/`, 검증 및 패키징 스크립트의
`scripts/`로 구성됩니다. 설정 화면은 Reactor가 호스팅하는 네이티브 WinUI 3 방향을
선택했으며 브라우저 UI가 아닙니다.
`extras/`의 선택적 동영상 프로젝트는 앱 빌드와 무관합니다.

[릴리스 안내](../RELEASING.md) · [소스 구조](../DEVELOPMENT.md#architecture) · [검증 게이트](../VERIFICATION_GATES.md)

</details>

---

**돌아오고 싶어지는 바탕 화면을 위해.**  
[Apache 2.0 라이선스](../../LICENSE) · [타사 고지](../../third_party/README.md)
