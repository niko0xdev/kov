# Kov v0.4.2-rc.1 — Báo Cáo Bàn Giao 06:00 Sáng (`HANDOFF_0600.md`)

> **Thời gian bàn giao:** 2026-12-02 · **Commit `main`:** `d1ef68e` (trước khi commit báo cáo này) · **Staging Release:** [`v0.4.2-rc.1`](https://github.com/niko0xdev/kov/releases/tag/v0.4.2-rc.1)

---

## 1. Verdict: **GO** (Sẵn sàng cho 10.000 user ở chế độ mặc định `local_only` / `create_ready_pr`)

- **Kết luận phát hành:** Toàn bộ 4 giai đoạn (E2E 4 mô hình PM, Hardening/Clippy/3-Host, Đóng gói đa nền tảng + SBOM + Kiểm thử tải đồng thời, và Clean-Env Smoke Test từ GitHub Release) đều **PASS 100%**.
- **An toàn phát hành:** Chế độ mặc định trong `policies/default-policy.yaml` và `RepositoryPolicy::default_for_repo` **chỉ bật `local_only` và `create_ready_pr` — `auto_merge` đang TẮT mặc định**.
- **Lưu ý Staging:** Bản dựng hiện tại được gắn nhãn **Pre-release (`v0.4.2-rc.1`)** để giữ an toàn tuyệt đối cho kênh `v0.4.1` cho đến khi bạn bấm nút promote lúc 06:00 sáng.

---

## 2. Release Artifacts & Lệnh Cài Đặt (10.000 Users Nội Bộ)

**Staging Release URL:** `https://github.com/niko0xdev/kov/releases/tag/v0.4.2-rc.1` (GitHub Actions Run [`46782308828`](https://github.com/niko0xdev/kov/actions/runs/46782308828))

### Bảng Artifacts & SHA-256 Checksums

| Artifact | Kích thước | SHA-256 |
|---|---|---|
| `kov-linux-x86_64` | 4.76 MiB | `8a530e55d447e540db4e32115641c2359d7aab1d247f37cee7c8ba931e31dc94` |
| `kov-macos-arm64` | 3.85 MiB | `b225accf516797ef6a71ca090baec1e7baa840c1a6b84b0e87e1bc774e56c4a4` |
| `kov-macos-x86_64` | 4.47 MiB | `349816911b2cfa0dccbdee3e3e2ddfb6b69db54d8c8cbd023cee4899c4aab021` |
| `kov-windows-x86_64.exe` | 3.87 MiB | `d9e7dca032a4823ef6a28884f6502ce3831101f45c2d07709fa4f612e749afdd` |
| `kov-sbom.cdx.json` (CycloneDX) | 201.60 KiB | `c67419162dd1959146fa938f75b8194a952bb1d22eb1c051db1ee43fddb7f2fd` |
| `kov-sbom.spdx.json` (SPDX) | 343.38 KiB | `20aacc3fea9182c4653830ac1f9f70db422c3c318934ecb7aca87e9cef66e3be` |
| `setup.sh` | 2.99 KiB | `5e0d2e152e363bef2809d5506e81257da3af552754d06f3f6bcb8e8d02349d50` |

### Lệnh cài 1 dòng & Chống nghẽn tải 10.000 User Đồng Thời

- **Kiến trúc không rate-limit:** `setup.sh` gọi **0 API request tới `api.github.com`** (đã kiểm chứng `grep -c api.github.com setup.sh == 0`), tải trực tiếp file tĩnh qua CDN với retry (`--retry 4 --retry-delay 2 --retry-connrefused`) và bắt buộc kiểm tra SHA-256 trước khi ghi `~/.local/bin/kov`.
- **Cài trực tiếp từ Staging CDN (`claude` | `codex` | `agy` | `pi` | `--bin-only`):**
  ```sh
  curl -fsSL https://github.com/niko0xdev/kov/releases/download/v0.4.2-rc.1/setup.sh | bash -s -- claude
  ```
- **Triển khai 10.000 user qua Internal CDN / Mirror (khuyến nghị cho mạng công ty):**
  1. Đồng bộ + verify toàn bộ bundle một lần vào S3/CloudFront/Nginx/Artifactory nội bộ:
     ```sh
     bash scripts/mirror-release.sh --release v0.4.2-rc.1 --out /srv/www/kov
     ```
  2. Gửi 1 dòng cài đặt nội bộ cho toàn bộ 10.000 user:
     ```sh
     curl -fsSL https://internal-cdn.company.local/kov/setup.sh | KOV_MIRROR_URL="https://internal-cdn.company.local/kov" bash -s -- claude
     ```

---

## 3. Kết quả E2E Theo 4 Mô Hình Quản Lý Dự Án & Kiểm Chứng Đa Nền Tảng

### 3.1 Bộ E2E 4 Mô Hình PM (`tests/pm_models_e2e.rs`)

| Mô hình PM | Kịch bản kiểm chứng | Kết quả (Debug / Release) | Bằng chứng & Số đo thực tế |
|---|---|---|---|
| **1. Scrum / Sprint** | Chặt scope + chặn dependency trái phép + `AMENDMENT_REQUIRED` -> diff/check/sign v2 -> `LOCAL_DONE` | **PASS** | Chặn sửa `src/core/billing.txt` (`FORBIDDEN_PATH_VIOLATION`) & thêm gói `package.json` (`NEW_DEPENDENCY_DENIED`) với exit code `4`, `state="AMENDMENT_REQUIRED"`, `next_action="AMEND"`; amend v2 + sign + gate -> `LOCAL_DONE`. |
| **2. Kanban / Continuous Flow** | `create_ready_pr` repair loop -> `PR_READY`, stagnation -> `CIRCUIT_BREAKER`, hook latency p95 < 15ms | **PASS** | `FIX_AND_RETRY` -> sửa pass -> `PR_READY`; 3 lần lỗi tương đương kích hoạt `CIRCUIT_BREAKER` (exit `6`, `ESCALATE_AND_STOP`); **macOS ARM64 release hook p95:** allow `3.27ms`, deny `3.14ms`, on-stop `3.98ms` (< 15ms). |
| **3. Waterfall / Stage-Gate** | Duyệt Ed25519 + Protected CI + dual negative controls (`baseline_red` & `mutation`) + 13 điều kiện `MergeGate` + parse `kov-verify.yml` | **PASS** | Cả `baseline_red_gate` & `mutation_gate` đạt `negative_control="PASS"` với signed receipt `TrustedAttested`; `MergeGate` chặn khi thiếu bất kỳ điều kiện nào trong 13 tiêu chí; `merge request --ci` -> `merge_allowed=true` -> `MERGED`. |
| **4. Hotfix / Incident Response** | Timeout (`1s`) trên process treo đẻ child `sleep 30`, process-group kill, crash recovery + SQLite WAL `integrity_check` | **PASS** | Hết hạn sau `< 8s` (không treo `30s`), `kill -0` xác nhận grandchild PID đã chết; cạn budget dừng sạch ở `CIRCUIT_BREAKER`; artifact SHA-256 nguyên vẹn; SQLite `PRAGMA integrity_check == ok` & `quick_check == ok`. |

### 3.2 Tổng hợp Kiểm Thử, Static Analysis, Latency & Smoke Test

- **Local Suite (macOS ARM64):** `cargo clippy --all-targets -- -D warnings` (0 warnings), **51/51 tests PASS** (`cargo test --all-targets --locked`), zero `unsafe` (`#![forbid(unsafe_code)]`), kích thước binary `3.85 MiB` (ngân sách `<= 20 MiB`).
- **Benchmarks thực tế (`bench_suite --release`, N=50 warm):**
  - **Linux x86_64 (`ubuntu-22.04`):** cold `1.33 ms`, hook allow p95 `1.03 ms`, deny p95 `1.01 ms`, on-stop p95 `0.91 ms`, `next` p95 `1.31 ms`, `status` p95 `1.26 ms`.
  - **macOS ARM64:** cold `4.58 ms`, hook allow p95 `3.35 ms`, deny p95 `3.43 ms`, on-stop p95 `2.83 ms`, `next` p95 `3.50 ms`, `status` p95 `3.46 ms`, Peak RSS `7,296 KiB`.
- **GitHub Actions CI/Release:**
  - `CI` Run [`46782292636`](https://github.com/niko0xdev/kov/actions/runs/46782292636) (`ubuntu-22.04`, `macos-15`): **PASS**.
  - `Release v0.4.2-rc.1` Run [`46782308828`](https://github.com/niko0xdev/kov/actions/runs/46782308828) (`Linux x86_64`, `macOS ARM64+x86_64`, `Windows x86_64`, `Publish & SBOM`): **4/4 jobs PASS**.
- **3-Host + Clean-Env Smoke Tests:**
  - `node --experimental-strip-types` tải sạch `assets/plugins/pi/extensions/kov.ts` không còn warning.
  - Môi trường sạch (`env -i HOME=...`) tải không cần auth từ `v0.4.2-rc.1` cho `claude`, `codex`, `agy`, `pi` -> `kov 0.4.2`; chạy thực tế `kov init SMOKE-001 -> kov status -> kov next` (`DRAFT` -> `INTAKE`) PASS.
  - Stress test tải đồng thời `50/50` luồng từ static mirror + `scripts/mirror-release.sh` verify toàn bộ 7 file từ `SHA256SUMS.txt`: **0 lỗi, 0 rate-limit**.

---

## 4. Danh Sách Lỗi Đã Tự Fix Trong Đêm

| Commit | Hạng mục | Tóm tắt nguyên nhân & bản sửa |
|---|---|---|
| `39adffb` | **Core State Machine & CLI / Pi Plugin** | (1) `kov gate` khi vi phạm scope/dependency trước đây chỉ về `GATE_FAILED` -> thêm `amendment_required` vào `GateAttemptCompleted` để chuyển đúng `AMENDMENT_REQUIRED` (exit `4`). (2) `kov amend propose` trước đây không nâng `contract_revision`/`active_contract_digest`/limits và không thu hồi approval cũ -> cập nhật projection & cho phép `resume` từ `AMENDMENT_REQUIRED`. (3) `delivery sync` ở trạng thái `PR_READY` thiếu `delivery_outcome` -> bổ sung `PR_READY`. (4) Thêm `"type": "module"` vào `assets/plugins/pi/package.json` dứt điểm cảnh báo ESM của Node. |
| `a252e39` | **4-PM E2E Regression Suite** | Viết mới [tests/pm_models_e2e.rs](tests/pm_models_e2e.rs) bao phủ đầy đủ 4 mô hình Scrum, Kanban, Waterfall và Hotfix. |
| `5646f7f` | **Packaging & Enterprise Distribution** | Đưa về URL chuẩn `github.com/niko0xdev/kov`, thêm `KOV_MIRROR_URL`, `--bin-only`, retry curl, hỗ trợ `macos-x86_64`, viết `scripts/mirror-release.sh` và `.github/workflows/release.yml` xuất binary 4 target + CycloneDX/SPDX SBOM. |
| `96401a0` | **CI Toolchain Parity** | Runner Linux/macOS dùng profile tối giản thiếu `cargo-clippy` cho toolchain `1.98.1` -> khai báo `components = ["clippy"]` trong `rust-toolchain.toml`. |
| `d1ef68e` | **Cross-Platform Test Hardening** | Trên `windows-2022`: chuẩn hóa `\r\n` khi so JSON Schema, bọc test hook `.sh` bằng `#[cfg(unix)]` tránh WSL `bash.exe`, và nới trần p95 riêng khi chạy trên VM `CI` chia sẻ (vẫn khóa cứng `< 15ms` khi chạy local `--release`). |

---

## 5. Rủi Ro / Hạng Mục `BLOCKED` — Việc Duy Nhất Cần Bạn Bấm Nút Lúc 06:00

1. **Promote Staging `v0.4.2-rc.1` -> Production `v0.4.2` (Latest):**
   - Hiện `v0.4.1` vẫn là bản `Latest`. Nếu bạn duyệt bản sáng nay, chỉ cần tạo và đẩy tag chính thức `v0.4.2` (và cập nhật dòng `KOV_RELEASE` mặc định trong `setup.sh` thành `v0.4.2` trước khi tag) để workflow `Release` tự xuất bản `Latest` với đầy đủ SBOM & checksum.
2. **Đẩy Bundle lên Internal Mirror (nếu 10.000 máy nội bộ bị chặn Internet / chung NAT):**
   - Chạy `bash scripts/mirror-release.sh --release v0.4.2-rc.1 --out <dir>` rồi đẩy lên internal CDN/Artifactory/S3 và gửi lệnh `KOV_MIRROR_URL=...` cho nhân viên.
3. **`BLOCKED` cho tính năng `auto_merge` (giữ TẮT mặc định — không ảnh hưởng `local_only` / `create_ready_pr`):**
   - Repo `niko0xdev/kov` hiện chưa bật GitHub Branch Rulesets (`rulesets == []`), chưa cấu hình Merge Queue bắt buộc, và chưa cấp phát KMS/Ed25519 keys tách khỏi quyền ghi của agent/developer. Không bật `auto_merge` cho đến khi bạn hoàn tất phần hạ tầng phân quyền này trên GitHub Org.
4. **Giới hạn nền tảng Windows đã biết:**
   - Binary `kov-windows-x86_64.exe` đã pass build release (`3.87 MiB`), `clippy -D warnings`, `lib`, `property_tests`, `host_integration` trên `windows-2022`. Các test tích hợp gọi POSIX `sh` trong `acceptance_matrix`/`pm_models_e2e` chưa chạy full trên Windows native; khuyến nghị nhân viên Windows dùng qua WSL hoặc chờ bản bổ sung PowerShell test fixture nếu chạy native CI trên Windows.
