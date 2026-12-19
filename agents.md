# firepush-pc — AI 协作约定（AGENTS.md）

> 本文件是仓库级规范。任何 AI 在本仓库改动代码、提交、发版前必须遵守。
> 与用户本次明确指令冲突时，以用户当次指令为准。

---

## 1. 项目概览

- **定位**：类 OBS 的 Windows 录屏 + 直播推流桌面应用。
- **技术栈**：Rust + GPUI（zed fork）+ FFmpeg（`ffmpeg_next`）+ Windows Graphics Capture。
- **运行时配置**：exe 同目录 `firepush.toml` 是唯一事实源（`base_url` / `env` / `version` / `buildcode`），不要在代码里写死 `base_url` 或 `env`。
- **启动方式**：双击启动器，`launcher.rs` 负责把 DLL 集中到 `FFmpeg/` 目录后再加载；`FFmpeg/` 不入库。
- **忽略项**：`target/`、`FFmpeg/`、`*.log`、`e3.txt`、`err.txt`、`rmerr.txt` 等见 `.gitignore`，不要提交。

---

## 2. 提交规范（Conventional Commits）

### 2.1 格式

```
<type>(<scope>): <subject>

<body>            # optional: motivation and before/after comparison

<footer>          # optional: BREAKING CHANGE / issue reference
```

**硬性要求：整条 commit message（subject / body / footer）必须用全英文，禁止出现任何中文字符或全角标点。** 规范和示例文档本身可用中文，但写入 git 的实际提交信息必须是英文。

示例：`fix(record): fix fake 7366 kbps audio bitrate via PTS epoch normalization`

### 2.2 type 取值（必填）

| type | 含义 | 仓库内示例 |
| --- | --- | --- |
| `feat` | 新功能 | `feat(record): decouple recording flow into standalone engine` |
| `fix` | 修复缺陷 | `fix(stream): fix memory growth and leak on stream stop` |
| `perf` | 性能优化（不改变行为） | `perf(capture): throttle capture and copy entire rows` |
| `refactor` | 重构（既非新功能也非修复） | `refactor(log): migrate logging to tracing` |
| `docs` | 仅文档 | `docs: document version and changelog rules` |
| `style` | 格式/样式，不影响逻辑 | `style(ui): remove redundant encoding page title` |
| `test` | 测试相关 | `test: add remux unit tests` |
| `build` | 构建系统或依赖变更 | `build: switch gpui family to crates.io` |
| `ci` | CI 配置 | `ci: add release pipeline` |
| `chore` | 杂项/清理 | `chore: clean up stale docs and build metadata` |
| `revert` | 回滚先前提交 | `revert: revert previous commit <hash>` |

### 2.3 scope（推荐）

`stream`(推流) · `record`(录制) · `audio`(音频) · `video`(视频) · `capture`(采集) · `ui`(界面) · `config`(配置) · `log`(日志) · `dep`(依赖) · `build`(构建) · `launcher`(启动器)

跨模块或不好归类时可省略 scope，写 `feat: xxx`。

### 2.4 subject 规则（英文）

- 用**英文**，动词原形开头，祈使语气（`fix` / `add` / `optimize` / `remove`），首字母小写，**不加句号**。
- 一句话说清 "what changed + how / key numbers"，避免 "optimize", "adjust", "minor changes" 这类空话。
- 使用 ASCII 标点，不写中文、全角符号或 emoji。
- 破坏性变更用 `!` 标记（`feat!: xxx` 或 `fix(ui)!: xxx`），并在 footer 写 `BREAKING CHANGE: ...`（英文说明）。
- body / footer 同样使用英文；关联 issue 写 `Refs: #123` / `Closes: #123`。

---

## 3. 版本号与 buildcode 规则（`firepush.toml`）

`[server]` 段两个字段职责分离，互不替代：

```toml
[server]
base_url = "http://127.0.0.1:5630/api/v1"
env = "pro"
version = "1.0.0"   # 对外发布的语义化版本，人工/明确指令才动
buildcode = 1       # 构建流水号，每次 commit 自增，机器维护
```

### 3.1 buildcode — 只要有 commit 就先 +1 ⚠️

- **每次产生 commit 前，必须先把 `buildcode` +1**，并把该改动**包含在这次 commit 里**。
- 不允许跳过，也不允许为 buildcode 单独造一次空提交（首次基线除外）。
- 单调递增，**永不重置**；version 升级时 buildcode 照常 +1，不归零。
- 当前基线：`buildcode = 1`（首次引入）；下一个 commit 必须是 `2`。

### 3.2 version — 只有明确指令才允许升级 ⚠️

- **仅当用户提示词明确写出目标版本**（如"升级到 1.1.0""version 升到 2.0.0"）时才可以改 `version`。
- AI **不得自行判断升级**：不因改动大、跨了模块、或"该发版了"就自动 bump；用户没说目标版本就保持原值。
- 用户只说"发版/提交"而未给目标版本时，**不要猜版本**，先按 3.1 走 buildcode +1，version 保持不动。

### 3.3 语义化版本原则（SemVer `MAJOR.MINOR.PATCH`）

| 升位 | 触发条件 | 例子 |
| --- | --- | --- |
| `MAJOR` x→ | 不兼容变更、架构重写、破坏性 API/配置 | 录制引擎整体替换、配置项语义变更 |
| `MINOR` →x.0 | 向后兼容的新功能 | 新增自动重连、新增启动器 |
| `PATCH` →x.y.1 | 向后兼容的缺陷修复、文案/样式 | 修复忙光标、修复假码率 |

升级时同时把 `BREAKING CHANGE` 写进变更记录。

---

## 4. 变更记录生成规则（`change-history.md`）

### 4.1 触发时机

- **仅当 `version` 发生升级时**生成并追加变更记录；单纯 buildcode +1 的提交**不**生成记录。
- version 未变时，不要重写或覆盖已有记录。

### 4.2 数据来源

- 范围：**上一个版本 tag** 到当前 HEAD 的提交历史。
- 推荐给每次 version 升级打 tag：`v<version>`（如 `v1.0.0`）。有 tag 时用：
  ```
  git log v<上一版本>..HEAD --pretty=format:'%h %s'
  ```
- 无 tag 时，以 `change-history.md` 中上一条版本号对应的 commit 为起点；仍无法确定则向用户确认，不要臆测起点。

### 4.3 生成步骤

1. 取范围内 `git log`，按 §2.2 的 type 归类。
2. 过滤 `chore` / `style` 等噪音，或合并到「其他」小节，不逐条堆砌。
3. commit message 为英文（见 §2）；**变更记录仍用中文重写成面向用户的描述**，不要照抄 commit message；带关键数值（如 `48kbps`、`8→3`、`1 MiB`）。
4. 在 `change-history.md` **顶部追加**新版本章节（新版本在上，降序），填写日期、version、buildcode。
5. 给版本升级那次 commit 打 tag `v<version>`，作为下次 diff 的起点。

### 4.4 文件格式

```markdown
## v1.1.0 (2026-12-19) · buildcode 12

> 一句话概述本版本主题。

### ✨ 新功能 (feat)
- 描述（`abc1234`）

### 🐛 修复 (fix)
- 描述（`abc1234`）

### ⚡ 性能 (perf)
- 描述（`abc1234`）

### ♻️ 重构 / 构建 (refactor / build)
- 描述（`abc1234`）

### 📝 文档 / 其他
- 描述（`abc1234`）
```

### 4.5 版本号原则

- **降序排列**，新版本在文件顶部；版本号唯一，不覆盖历史章节。
- 日期用真实提交日期（东八区），不要写未来日期。
- 每条带短 hash 便于追溯；一个版本一个章节，不拆成多次小块追加。

---

## 5. 每次提交的标准动作清单（Checklist）

```
[ ] buildcode +1，并写入 firepush.toml，包含进本次 commit
[ ] commit message 符合 §2 的 Conventional Commits，且 subject/body/footer 全部为英文、无中文字符
[ ] 若本次升级 version：明确目标版本 → 生成变更记录 → 更新 change-history.md → 打 tag v<version>
[ ] cargo build --release 通过（用户要求发布构建亲自测试）
[ ] 未提交 target/、FFmpeg/、*.log、临时文件
[ ] 未经用户明确指令，不 commit、不 push
[ ] 用户确认后，commit 并推送 origin/master（gitlab.weimiaocaishang.com）
```

---

## 6. 项目特有架构约定

- **源 ID**：内部用 UUID v4，与显示名/排序解耦。
- **源命名**：显示名用中文类别（摄像头/屏幕采集/推送源/邮件源）；同类排序，类内首位不加数字，后续加 2/3…（非全局编号）。
- **编码模式**：`video_enc_mode` / `audio_enc_mode` 解耦，参考 OBS，四组合都要生效。
- **音频默认**：`aac` / `44100` / `2ch` / `48kbps`。
- **录屏时间戳**：PTS epoch normalization，保证直播+录制共存时音画对齐。
- **日志**：`tracing` + 自研 `SizeRollingWriter`（单文件 1 MiB，保留 10 个，非阻塞）。

---

## 7. 协作红线（用户习惯）

- **先分析、后动手**：用户要求"列一下你理解的""别 code""仅仅分析回答"时，只输出分析与方案，不改代码。
- **"开始实施"才编码**；"开始改但别提交"只改不提交；起服测试时不改任何代码。
- **docx 修改**：AI 改动必须用红字标出，其他排版文字保持不变。
- **中文、简洁、结构化输出**（表格 / ✅ / ⚠️）。
- **HTML 输出**：自包含、资源内联、不依赖外部 CDN。
