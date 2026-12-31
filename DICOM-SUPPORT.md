# DICOM 가져오기와 내보내기

예제 뷰어에서 **DICOM / Archive**로 파일을 여러 개 선택합니다. **Export → Download organized ZIP**은 선택한 입력 전체를 다시 읽습니다. 현재 보고 있는 시리즈만 내보내는 기능은 아닙니다. 환자 정보가 원본에 그대로 남습니다. 출력 전 기록이나 마스크를 합성하지 않습니다. 회색조 영상의 현재 축상 슬라이스는 **PGM preview** 또는 **Pixel values (TXT)** 로 별도 저장할 수 있습니다.

**Metadata → Inspect file**에서 개별 파일을 선택하면 태그를 확인할 수 있습니다. 전체 파싱이 실패하면 픽셀 앞부분만 읽어 편집을 막습니다. PDF가 내장된 경우 파일로 내려받습니다. PDF의 안전성이나 내용을 검증하지는 않습니다.

## 소스 비교

각 저장소의 아래 리비전에서 src 트리 전체를 대상으로 기능과 심벌을 검색하고 관련 구현을 대조했습니다. 원본 앱을 모두 실행하거나 모든 줄을 검토한 결과는 아닙니다.

| 참고 구현 | 기존 OpenHealth | 이번 반영과 차이 |
| --- | --- | --- |
| [DicomReader의 태그·픽셀 텍스트와 PGM](https://github.com/slabua/dicomreader/blob/67cb073234e10b75974036b59866fa4f46a6b66c/src/dicomreader/DicomReader.java) | JSON 메타데이터와 렌더링 | 변환 후 픽셀 수치 TXT, 기본 윈도우를 적용한 P5 PGM. 저장 원시값이 필요하면 원본 ZIP 사용 |
| [Scanbox의 파일 수집과 프레임 처리](https://github.com/brenozoid/scanbox/blob/6eebe330f09a6137a9b14c9b3bb16301c636fc77/src/main.js) | ZIP, JPEG 2000, 다중 프레임, 위치 기반 정렬 | 확장자 없는 압축 항목과 OF·OD 영상 처리. 파일명보다 환자 좌표와 인스턴스 순서를 우선함 |
| [DWV ZIP](https://github.com/ivmartel/dwv/blob/349bac1133360b8e2ea7f7bac57354cfc13c93b7/src/io/zipLoader.js) | 단일 ZIP 순회 | 이름 필터 없이 중첩 압축 순회. 오류 시 이번 추가분 복구 |
| [DWV DICOMDIR](https://github.com/ivmartel/dwv/blob/349bac1133360b8e2ea7f7bac57354cfc13c93b7/src/dicom/dicomDir.js) | 일반 메타데이터 | 활성 파일 참조를 상대 경로 목록으로 반환. 자동 외부 파일 접근 및 새 DICOMDIR 생성은 하지 않음 |
| [DWV Writer](https://github.com/ivmartel/dwv/blob/349bac1133360b8e2ea7f7bac57354cfc13c93b7/src/dicom/dicomWriter.js) | 개별 태그 수정 | 원본 묶음과 목록 생성. 임상 비식별화 규칙은 제공하지 않음 |
| [DWV DICOM 모듈](https://github.com/ivmartel/dwv/tree/349bac1133360b8e2ea7f7bac57354cfc13c93b7/src/dicom) | 자체 마스크, 주석, DICOMweb multipart, 3D 재구성 | 헤더 없는 일부 데이터셋과 내장 PDF 추가. SEG·RTSTRUCT·SR 전용 객체의 화면 중첩과 표준 재저장은 미지원 |

## 엔진 API

| op | 동작 |
| --- | --- |
| add → catalog | DICOM, ZIP, 7z, TAR(ustar/GNU), GZIP, BZIP2, XZ. tar.gz, tgz, tar.xz, tar.bz2 및 중첩 압축도 바이트로 판별 |
| header / metadata | 픽셀 전 태그 / 전체 태그를 JSON으로 반환. 잘린 픽셀을 복원하지 않음 |
| dicomdir / document_pdf | 참조 경로 JSON 배열 / PDF 원본 바이트 |
| export_zip | 입력 파일이나 압축 하나를 정리한 ZIP으로 반환 |
| export_begin → export_add 반복 → export_finish | 여러 파일을 하나의 ZIP으로 반환. 오류 시 처음부터 다시 시작. export_cancel로 취소 |
| export_pixels / export_pgm | catalog 후 series, index를 0부터 지정. 축상 수치 TXT 또는 8비트 PGM. 현재 화면의 회전, 마스크, 사용자 윈도우 조정은 미포함 |

출력은 `Study-0001/Series-0001/Image-000001-00001.dcm` 형태입니다. Study/Series UID로 분리하고 같은 번호도 입력 순번으로 구분합니다. UID가 없는 그룹은 따로 보관합니다. 루트의 manifest.json은 경로·인스턴스 번호·크기·제외 개수를 기록합니다. SOP Instance UID가 없는 항목, 기존 DICOMDIR, 일반 문서와 기타 파일은 제외합니다. 헤더 기준 선별이므로 손상된 픽셀이나 미지원 전송 구문도 보존될 수 있습니다. 원본을 보관하는 기능이며 진단용 무결성 검사가 아닙니다.

## 범위와 제한

- 입력 하나와 개별 압축 항목은 최대 128 MiB, 한 입력의 누적 해제량은 512 MiB, 중첩은 4단계, 항목은 4,096개입니다. 세션은 4,096개 슬라이스·건너뛴 항목 합계와 128 Mi 복셀 예산을 사용합니다. 출력 한 묶음은 원본 합계 126 MiB, 4,095개 항목까지입니다. 큰 검사는 나누어 처리해야 합니다.
- 암호화·분할 압축, RAR, 일부 특수 코덱은 지원하지 않습니다. 파일 이름을 디스크에 풀지 않습니다. 손상된 압축은 실패할 수 있고, 영상으로 읽을 수 없는 일반 항목은 skipped에 집계됩니다.
- 헤더 없는 원시 데이터셋은 그룹 0008부터 시작하며 SOP Class 및 Instance UID가 있는 네이티브 암묵적 LE 또는 명시적 LE/BE로 한정합니다. 이 경우 header도 전체 데이터셋을 읽습니다.
- OF/OD는 유한한 MONOCHROME2 단일 채널을 f32로 표시합니다. 부동소수점 패딩이나 Modality LUT가 있으면 거부합니다. PDF/RTF/텍스트 단독 파일은 SDK importReport로 가져옵니다.

## 웹 화면과 압축하지 않은 폴더

- **Open folder**에서 하위 폴더까지 검사합니다. 확장자가 없는 영상도 읽으며 압축 파일은 **DICOM / Archive**에서 엽니다. 여러 시리즈가 있으면 목록에서 하나를 고릅니다. 큰 시리즈는 프레임과 복셀 한도에 맞춰 나뉩니다.
- **Export**에서 단면 또는 3D Canvas를 PNG나 WebP로 저장합니다. 윈도우와 반전은 반영하고 CSS 확대·이동, SVG 눈금과 십자선은 제외합니다. WebP 품질은 0.98이며 손실이 있을 수 있습니다.
- **RAW**는 현재 위치의 축상 한 장입니다. 파일명에 번호·가로×세로·자료형이 표시됩니다. 헤더와 행 패딩 없이 왼쪽 위부터 행 순서로 저장합니다. 회색조는 변환 후 수치인 Float32 little-endian, 색상은 RGB 8비트 교차 배열입니다. 원본 DICOM 픽셀 태그와 다를 수 있습니다.
- 엔진의 `folder_info`는 시리즈 구분용 해시, 모달리티 및 크기를 반환합니다. `export_raw`는 catalog 이후 0부터 시작하는 series, index를 사용합니다. 영상 자체에 새겨진 환자 정보가 남을 수 있습니다.

## 탐색과 3D 재구성

- Step에서 한 번에 이동할 슬라이스 수를 고릅니다. 이전·다음, 방향키, 휠에 적용됩니다. Page Up/Down은 10장, Home/End는 처음과 끝입니다. 재생은 렌더링된 프레임을 확인한 뒤 한 장씩 이동합니다.
- X/Y/Z는 0부터 시작하는 원본 격자의 위치입니다. 카메라 회전과 독립적으로 이동하며 MPR 단면과 십자선을 동기화합니다. 환자 좌표계의 mm 단위와 구분합니다.
- 폴더는 먼저 헤더를 검사하고 선택된 시리즈 또는 묶음만 픽셀을 디코딩합니다. 긴 헤더는 개별 파일 전체를 다시 읽을 수 있습니다. 선택 후에는 3D 재구성과 임의 단면 접근을 위해 묶음 전체를 메모리에 보관합니다. 2D 렌더 캐시는 최대 24 MiB 또는 32장이고 편집 마스크를 제외합니다. 새 검사에서는 캐시를 교체합니다.
- 일반 add는 바이트가 동일한 파일만 중복으로 집계합니다. 같은 SOP UID라도 바이트가 다르면 버리지 않습니다. 원본 ZIP 저장 시 입력을 보존합니다.
- Volume은 범위에 들어가는 경계면을 합성하고 MIP는 각 광선에서 가장 큰 값을 표시합니다. Max를 입력하면 MIP도 지정한 범위만 검색합니다. Surface는 Marching Cubes 기반이며 STL에 같은 범위를 적용합니다.
- CT 표시 프리셋은 편집 가능한 탐색용 예시입니다. Bone은 표면, Contrast vessels는 범위 제한 MIP, Soft tissue는 반투명 볼륨, Exclude dense voxels는 고밀도 값을 숨기는 볼륨을 사용합니다. 밀도가 겹치는 구조가 함께 보이거나 가려질 수 있습니다. 해부학적 분할이나 실제 조직 삭제가 아닙니다. 원본 및 RAW는 변경하지 않습니다.
- [MedGemma 1.5 모델 카드](https://developers.google.com/health-ai-developer-foundations/medgemma/model-card-v1.5)는 CT·MRI 해석을 다루며 복셀 복원용 모델로 검증하지 않았습니다. 이 뷰어는 외부 추론을 호출하지 않습니다.

### 연결 영역만 표시하거나 숨기기

3D 영상에서 기준점을 선택하거나 X/Y/Z를 입력한 뒤 Threshold와 Max를 설정합니다. **Isolate connected**는 기준점에서 같은 값 범위로 이어지는 6방향 인접 복셀을, **Hide connected**는 그 영역을 제외한 나머지 범위 내 복셀을 이진 마스크로 표시합니다. 모서리만 접하는 복셀은 연결하지 않습니다. 선택은 전체 스택에 적용하고 Slice ±10은 표시 범위만 제한합니다. **Restore**로 마스크를 제거합니다. 수동 편집 마스크를 덮어쓰지 않으며 자동 선택 중에는 브러시를 사용하지 않습니다. 전체 마스크는 최대 64 Mi 복셀, 탐색 대기열은 최대 4 Mi 항목입니다. 범위가 너무 크거나 기준점이 범위 밖이면 기존 상태를 유지합니다.

## 검증 기록

- 기존 agy 검토 5회와 추가 10회가 정상 종료했습니다. 별도로 결과 반환 도중 연결이 끊긴 1회는 횟수에서 제외하고 세 지적을 반영했습니다. 관련 소스 구간을 대상으로 한 방어적 코드 검토이며 저장소 전체를 15번 검증한 것은 아닙니다.
- 주요 수정은 디코더 조기 해제, 프레임 수와 크기 검증, 실패한 추가 작업의 자원 사용량 복원, 부동소수점 중간 복사 제거, Worker 실패 처리, 이전 시리즈의 Canvas 무효화와 잘못된 폴더 항목 건너뛰기입니다.
- 후속 성능 개선은 셀 경계의 네 표본을 다음 셀에서 재사용하는 Marching Cubes, MIP 표시와 선택의 범위 일치, 슬라이스 캐시, 바이트 단위 중복 제외입니다. 새 3D 기능은 별도 회귀 테스트 대상입니다. 장비 부하가 높아 전후 FPS나 메모리 감소율은 측정하지 않았습니다.
- Chrome 합성 영상에서 5장 이동 및 복귀, Z 좌표, 네 가지 CT 표시 범위, 연결 마스크와 복원, 하위 폴더·확장자 없는 파일, PNG·WebP 파일 시그니처와 RAW 값을 검사했습니다. 실제 로컬 폴더는 별도로 SDK와 WASM 색인 경로에서 검사했습니다. 이 검사는 임상 정확도나 자동 장기 분할을 검증하지 않습니다.
