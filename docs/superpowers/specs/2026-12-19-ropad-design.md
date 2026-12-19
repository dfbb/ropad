# Ropad 设计文档（macOS 原生无限记事本）

- **日期**：2026-12-19
- **目标平台**：macOS（Apple Silicon / Intel，原生 AppKit GUI）
- **开发语言**：Rust（Edition 2024）

---

## 1. 设计初衷与核心定位（Intent & Why）

**Ropad** 是一个用 Rust 编写的 macOS 原生**永久保存型无限记事本**。

日常工作中有大量零散文本、笔记片段、命令与 Markdown 文稿需要随手留存。传统笔记应用要求“新建文件 → 起名 → 归类 → 保存”，剪贴板工具又往往是倒序临时缓存且容易覆盖丢失。Ropad 将整本笔记收敛为**一条按时间正序向下生长的连续卡片长卷**：

1. **零摩擦沉淀**：随手 `Cmd+V` 即可在长卷最底部追加一张带粘贴时间戳的新卡片。
2. **先看后编，阅读清爽**：卡片默认最多展示随窗口宽度动态折行的 **10 个视觉行**（Markdown 渲染效果），长内容可一键展开全文阅读，再点一次内容才进入 Markdown 源码编辑，操作另一张卡片时其余卡片自动收起回 10 行。
3. **永久留存、软删除与全版本可回溯**：每张卡片每次修改保存都会生成新的不可变历史版本，可随时恢复任意历史版本；卡片提供需二次确认的删除按钮，但底层仅在 SQLite 中标记为隐藏（软删除），物理数据与历史版本永不抹除。
4. **海量规模依然丝滑**：通过视口虚拟化与按需加载，即使积累几十万行文本也能保持 macOS 原生流畅滚动、实时缩放重排与毫秒级全文搜索。

---

## 2. 目标、非目标与反目标（Goals / Non-Goals / Anti-Goals）

### 2.1 目标（Goals）
- 单一连续上下滚动界面，按粘贴时间**正序排列**（旧卡在上、最新粘贴卡片在最底部）。
- 支持 Markdown 文本粘贴与编辑，自动忽略/剥离图片；查看态渲染 Markdown 排版，编辑态展示并编辑原始 Markdown 源码。
- 折叠态限制为 **10 个动态视觉折行**（随窗口变宽/变窄实时改变每行容纳字数与 10 行总展示内容长度）。
- 右下角操作入口（展开/收起、一键拷贝、历史版本回溯、删除）及顶栏图标全部采用自制 **`16×16` 日式像素图标（Dot-Art）**，最近邻采样保持锐利点阵。
- 全部数据实时持久化至 `~/.ropad/ropad.sqlite` 并在重启后完整恢复；每累计新增 10 张卡片自动将全量数据（含全部历史版本与设置）备份至 `~/Documents/ropad.sql.gz`。
- 内置源自 `/Users/dfbb/Sites/apps/dorat` 的 10 款最常用主题，支持应用内一键切换并自动保存。
- 全局搜索所有卡片内容，几十万行规模下流畅滚动与检索。

### 2.2 非目标（Non-Goals）
- 不支持图片粘贴、图片渲染或附件文件存储。
- 不做多文件夹/多标签页/树状目录管理（全局唯一连续卡片流）。
- 不做云同步或联网账号体系（纯本地 SQLite + 本地 `sql.gz` 备份）。

### 2.3 反目标（Anti-Goals —— 出现即视为体验失败）
- **任何形式的物理数据或历史丢失**：在 SQLite 中执行物理 `DELETE` 抹除卡片/版本，或覆盖更新旧版本导致无法回退历史版本。
- **碎片化垃圾版本刷屏**：在打字过程中按毫秒防抖直接生成几十个半成品历史版本（草稿防崩溃与正式版本提交必须分离）。
- **死板按 `\n` 截断而非视觉行重排**：把“10 行”做成固定 10 个换行符，导致单段无换行长文撑爆屏幕，或缩放窗口时每行显示长度不随窗口宽度动态变化。
- **海量文本卡顿或像素图标发虚**：几万张卡片全部常驻内存导致卡死，或 `16×16` 像素图标被双线性插值拉伸得模糊发虚。

---

## 3. 硬性约束（Constraints）

- **数据路径**：主数据库固定为 `~/.ropad/ropad.sqlite`；全量压缩备份固定为 `~/Documents/ropad.sql.gz`（每新增 10 张卡片触发）。
- **原生体验**：纯 Rust 编写，macOS 原生窗口、触控板惯性滚动、完整中文输入法（IME）候选框支持与系统剪贴板交互。
- **构建与签名规范**：本地 macOS `.app` 打包通过环境变量（如 `ROPAD_CODESIGN_IDENTITY` / `DORAT_CODESIGN_IDENTITY`，未设置时回退 `-` ad-hoc 签名）传入签名身份，严禁在任何代码、脚本或配置文件中硬编码个人签名身份、邮箱或 Team ID。

---

## 4. 架构方案对比与选型（Approaches）

在讨论阶段我们评估了三种 Rust macOS 原生 GUI 方案：

1. **方案 1（已选定）：`objc2` 原生 AppKit 虚拟化卡片池 + TextKit**
   - **做法**：使用与 `dorat` 同源的 `objc2` / `objc2-app-kit` 绑定；滚动容器采用原生 `NSScrollView` 搭配基于树状数组（Fenwick Tree）高度索引的**虚拟卡片视图复用池**（内存仅挂载视口内约 12~20 张折叠卡片视图，且处于展开/编辑态的唯一活跃卡片独立钉住不参与滚动回收）；查看态在自定义 `NSView` 中通过 TextKit（`NSTextStorage` + `NSLayoutManager` + `NSTextContainer`，`lineBreakMode = ByWordWrapping`，折叠态设 `maximumNumberOfLines = 10`）直接绘制 `NSAttributedString` 字形并随窗口宽度实时重排；编辑态仅在当前唯一编辑卡片内联挂载单例原生纯文本 `NSTextView`（无嵌套滚动条，关闭 `allowsNonContiguousLayout` 以精确同步全文高度）。
   - **优势**：100% 纯正 macOS 120Hz 触控板弹性滚动与中文 IME 体验；TextKit 原生支持按实时宽度动态折行并精确限制 10 个视觉行；二进制体积仅 ~3 MB，启动极快。
   - **取舍**：需用 `objc2` 封装一套清晰的 AppKit 视图与委托层。

2. **方案 2（未选）：`objc2` + `Metal` / `CoreText` 全自绘画布 + 浮动编辑框**
   - **取舍**：需自行实现比例字体混排 Markdown 折行器、动态 10 视觉行截断、滚动物理与命中测试，工程复杂度翻倍且阅读态交互不如 TextKit 自然。

3. **方案 3（未选）：纯 Rust 跨平台自绘框架（`iced` / `egui` + `wgpu`）**
   - **取舍**：中文输入法跟随、触控板惯性手感与万行大文本编辑性能均有明显“非原生感”，且包体积膨胀至 20 MB 以上。

---

## 5. 核心交互与视觉规格（User-Decided Product Behavior）

### 5.1 窗口整体布局

```text
┌─ ● ● ● ── [🔍 搜索全部卡片... (⌘F)] ────────── [共 1,248 张] [🎨 主题▾] ─┐
│                                                                           │
│  ┌─ 2026-12-19 10:15:03 ───────────────────────────────────────────────┐  │
│  │ 部署备忘（Markdown H1 渲染）                                        │  │
│  │ ┃ cargo build --release                                             │  │
│  │ ...（随当前窗口宽度自动折行，默认最多显示 10 个视觉行）             │  │
│  │                                          [删除] [历史] [展开] [拷贝] │  │
│  └─────────────────────────────────────────────────────────────────────┘  │
│                                                                           │
│  ┌─ 2026-12-19 11:46:55  v2 ───────────────────────────────────────────┐  │
│  │ ## 最新笔记（位于整个连续记事本最底部）                             │  │
│  │ - 再点一次内容区域进入 Markdown 源码编辑▌                           │  │
│  │                                          [删除] [历史] [收起] [拷贝] │  │
│  └─────────────────────────────────────────────────────────────────────┘  │
└───────────────────────────────────────────────────────────────────────────┘
```

- **正序连续长卷**：卡片按首次粘贴时间从上到下正序排列，**最新粘贴的卡片永远追加在最底部**；首次启动尚无可见卡片时，画布居中展示极简引导文案（`按 ⌘V 粘贴文字，自动新增卡片`）。
- **自动定位**：应用启动恢复数据后，默认滚动定位至最底部最新卡片；在非编辑态按 `Cmd+V` 新增卡片后，列表自动滚到底部展示新卡片（若当前正处于搜索过滤态，先清空搜索或切回完整流并滚到底部展示新粘贴的卡片，确保用户立刻看到归档结果）。

### 5.2 卡片三态状态机与动态 10 视觉行

全局在任意时刻**最多只有 1 张活跃卡片**处于“展开查看态”或“源码编辑态”，其余所有卡片一律处于“折叠查看态（≤10 视觉行）”。

| 状态 | 文本呈现 | 高度与折行规则 | 触发与流转方式 |
| :--- | :--- | :--- | :--- |
| **1. 折叠查看态**<br>(`CollapsedView`，默认) | **Markdown 渲染视图** | 随当前窗口宽度动态折行，最多显示 **10 个视觉行**（不足 10 视觉行则按实际内容高度贴合） | • 若当前宽度下内容溢出 10 视觉行：点击右下角 `[展开]` 像素图标 → 进入 **展开查看态**；直接点击折叠卡片内容区域也先进入 **展开查看态**（防误触编辑）<br>• 若当前宽度下内容 `≤10` 视觉行（本来已完整可见，无 `[展开]` 图标）：点击内容区域 → 直接进入 **源码编辑态** |
| **2. 展开查看态**<br>(`ExpandedView`) | **Markdown 渲染视图** | 全文完整展开，随窗口宽度动态折行 | • **再点击一次卡片内容区域** → 进入 **源码编辑态**<br>• 点击右下角 `[收起]` 像素图标或按 `Esc` → 回到 **折叠查看态**<br>• 点击/展开另一张卡片 → 当前卡自动回到 **折叠查看态** |
| **3. 源码编辑态**<br>(`ExpandedEdit`) | **Markdown 原始源码**（可光标编辑） | 全文完整展开，随窗口宽度动态折行 | • 点击右下角 `[收起]` 像素图标或按 `Esc` → 若文本有修改则保存为新版本，回到 **折叠查看态**<br>• 点击/展开另一张卡片 → 当前卡若有修改先自动保存为新版本，再自动回到 **折叠查看态** |

- **窗口缩放联动与 10 行溢出判定**：拖拽改变窗口宽度时，卡片内容区宽度同步变化，单行可容纳字数随之增减。TextKit 执行 `ensureLayoutForTextContainer` 后，通过 `NSMaxRange(glyphRangeForTextContainer) < numberOfGlyphs` 精确判定当前宽度下是否溢出 10 个视觉行（若 `char_count > 4096` 且 `preview_head` 因剥离图片/长链接后渲染不足 10 行，则按 `id` 回退加载完整 `current_content` 重新排版判定）。原本超出 10 视觉行的卡片在窗口拉宽后若能装入 10 视觉行内，`[展开]` 图标自动隐藏；缩窄后重新溢出时 `[展开]` 图标自动恢复显示。
- **焦点、菜单响应链与编辑器纯净配置**：
  - 应用构建标准 `Edit` 菜单（`undo:`、`redo:`、`cut:`、`copy:`、`paste:`、`selectAll:`，`target = nil` 走 AppKit First Responder 响应链），使 `NSTextView`、`NSSearchField` 与主列表 `FeedView`（实现 `paste:` 新建卡片，并在退出编辑态时接管 `firstResponder`）原生互通。
  - 单例 `NSTextView` 显式关闭 `isRichText`、`importsGraphics` 及智能引号/智能破折号/自动文本替换（防止篡改 `---` 等 Markdown 源码），每次切换到新卡片绑定时调用 `undoManager.removeAllActions()` 隔离撤销栈；`Esc` 退出通过 `NSTextViewDelegate` 的 `cancelOperation:` 触发，避免打断中文输入法（IME）候选词取消。

### 5.3 粘贴、Markdown 范围与拷贝
- **粘贴分流**：
  - **非编辑态**（未挂载编辑器焦点，且焦点不在顶部搜索框内）按 `Cmd+V`（或菜单“粘贴”）：从 `NSPasteboard` 读取纯文本（`NSPasteboardTypeString`），若剪贴板仅有图片或文本为空则忽略；若包含 Markdown 图片语法 `![alt](...)`，保留纯文本并在查看态渲染时忽略图片标签（不加载本地或远程图片），在最底部创建一张新卡片（`v1`）。
  - **编辑态内**按 `Cmd+V`：仅将剪贴板纯文本粘贴至当前编辑卡片的光标/选区位置（不拆出新卡片）。
  - **搜索框聚焦时**按 `Cmd+V`：正常粘贴搜索关键词。
- **支持渲染的 Markdown 语法**：标题（`H1`~`H6` 字号与粗体着色）、粗体、斜体、删除线、行内代码（等宽字体 + 主题底色）、多行代码块（Fenced Code Block，等宽字体 + 代码块区块底色）、有序/无序列表、引用块（`>` 前缀高亮竖线/缩进）、分隔线与超链接文本着色；显式忽略图片语法。
- **一键拷贝**：点击卡片右下角 `16×16` `[拷贝]` 像素图标，将该卡片**当前完整原始 Markdown 文本**（若该卡正处于 `ExpandedEdit` 则直接读取 `NSTextView` 当前实时文本；否则即使处于 10 行折叠态也按需读取整张卡全文）写入系统剪贴板，并将图标短暂（`900ms`）切换为 `16×16` 像素对勾反馈图标。

### 5.4 软删除、永久保存与多版本历史恢复
- **二次确认软删除（SQLite 永不物理删除）**：
  - 卡片右下角提供 `16×16` 日式像素 **`[删除]` 图标**（悬浮时采用主题 `danger` 警示色着色，且与最右侧高频 `[拷贝]` 图标隔开防止误触）。
  - 点击 `[删除]` 图标后弹出原生确认对话框（`NSAlert` Sheet，默认焦点在“取消”或明确提示“确认删除这张卡片吗？卡片将不再显示，但原始数据仍保留在数据库中”），用户点击**确认删除**后才生效。
  - 确认后仅在 SQLite 中将该卡片更新为 **`is_deleted = 1` 并记录 `deleted_at_ms`**（绝不执行物理 `DELETE`，其 `cards` 行与所有 `card_versions` 历史版本均完整保留在 `~/.ropad/ropad.sqlite` 及 `~/Documents/ropad.sql.gz` 备份中）；主列表与搜索结果仅展示 `is_deleted = 0` 的未隐藏卡片。
- **版本创建时机与统一收口（`finish_edit`）**：
  - 卡片粘贴创建时写入初始版本 `v1`。
  - 编辑过程中每停顿 `400ms` 将未提交改动写入 `cards.draft_content` 防崩溃。应用启动时**先于** `CardMeta` 索引扫描执行草稿恢复：对 `draft_content IS NOT NULL AND is_deleted = 0` 的记录，若 `draft_content != current_content` 则收敛生成新版本 `v(N+1)` 并同步更新 `current_content`、`preview_head`、`char_count`、`newline_count`、`updated_at_ms`，随后统一置 `draft_content = NULL`。
  - 当用户**完成一次编辑保存**（统一调用 `finish_edit`：点 `[收起]`、按 `Esc`、切换到其他卡片、触发搜索过滤、点击本卡 `[历史]` 恢复或 `[删除]` 确认前、关闭窗口/退出应用，以及在编辑态内按 `Cmd+S`）时：立即取消 `400ms` 草稿定时器；若 `new_content != current_content` 则在事务内新增 `v(N+1)` 并更新派生列；**无论内容是否变更，均显式将 `draft_content` 置为 `NULL`**（防止“修改后又撤回原内容”残留旧草稿在重启时产生幽灵版本）。
- **历史版本查看与恢复**：
  - 当卡片存在历史修改（`current_version >= 2`）时，卡片标题栏版本号旁与右下角操作区显示 **`16×16` 日式像素 `[历史]` 图标**。
  - 点击 `[历史]` 图标弹出版本菜单/历史预览面板，按版本号倒序展示所有历史版本（如 `v3 · 2026-12-19 11:48 (当前)`、`v2 · 2026-12-19 11:45`、`v1 · 2026-12-19 11:40 (初始)` + 首行摘要/全文预览）。
  - 选择任意旧版本点击恢复时，将该旧版本文本**作为最新一个版本 `v(N+1)` 追加保存**（例如从 `v3` 恢复 `v1` 会生成内容等于 `v1` 的 `v4`），保证连被覆盖前的 `v3` 也永久保留在历史中可再次找回。

### 5.5 自制 `16×16` 日式像素图标（Dot-Art）
所有入口图标均由项目内置的 `16×16` 点阵矩阵生成 RGBA 纹理，并通过 `NSImageInterpolationNone`（最近邻无插值）绘制，确保在 Retina 屏幕下像素边缘清晰锐利，色彩随当前主题动态着色（双色/三色复古像素轮廓 + 主色高光）：
1. **`expand`（16×16）**：日式像素向下展开箭头/卷轴图标（点击进入展开查看态）。
2. **`collapse`（16×16）**：日式像素向上收起图标（点击收起回 10 行折叠态）。
3. **`copy` / `copied`（16×16）**：日式像素双页文书图标 / 拷贝成功像素对勾图标。
4. **`history`（16×16）**：日式像素复古时钟/回溯箭头图标（查看与恢复任意历史版本）。
5. **`delete`（16×16）**：日式像素垃圾桶图标（二次确认后软删除隐藏卡片，悬浮呈主题警示色）。
6. **`search` & `theme`（16×16）**：顶部栏像素放大镜与像素调色盘图标。

---

## 6. 存储、备份、搜索与虚拟化技术设计

### 6.1 模块划分
采用清晰的双层架构，既保证纯逻辑层 100% 可做自动化集成测试，又让 macOS 原生 UI 层薄而专注：
- `src/core/`（平台无关核心库）：
  - `db.rs`：SQLite Schema、WAL 连接、卡片创建、草稿防崩溃、多版本追加与历史恢复、搜索查询、设置读写。
  - `backup.rs`：每满 10 张新增卡片的一致性 SQL 导出 + `flate2` gzip 流式压缩 + 临时文件原子替换 `~/Documents/ropad.sql.gz`。
  - `markdown.rs`：基于 `pulldown-cmark` 的无图片渲染文本与样式提取器（剥离图片标签后输出纯展示字符串及基于 **UTF-16 码元偏移**的富文本样式区间与搜索高亮区间，与 Objective-C `NSAttributedString` / `NSRange` 严格对齐，杜绝 Emoji 与中日文越界）。
  - `theme.rs`：提取自 `dorat` 的 10 款内置主题精确配色与 `derive_chrome_palette` UI 派生色板算法。
  - `icons.rs`：自制 `16×16` 日式像素图标点阵定义与主题化 RGBA 光栅化器。
  - `fenwick.rs`：支持数十万卡片动态行高 `O(log N)` 单点更新与前缀和二分查找（`y_offset -> card_index`）的树状数组虚拟布局索引。
- `src/macos/`（`objc2` AppKit 原生界面层）：
  - `app.rs` / `window.rs`：应用生命周期、原生菜单（`Cmd+V` / `Cmd+F` / `Cmd+S` / `Cmd+Q`）、顶栏（搜索框 + 主题切换器）、窗口缩放监听。
  - `feed_view.rs`：基于 `NSScrollView` 的虚拟卡片复用池（`CardCellView` 回收与按需绑定、窗口缩放宽度重排、滚到底部与锚点防跳动）。
  - `card_view.rs`：单张卡片三态渲染（时间戳与版本头部、TextKit 10 视觉行/全文渲染视图、单例复用 `NSTextView` 源码编辑器、右下角 `16×16` 像素图标按钮与历史版本弹出菜单）。

### 6.2 SQLite Schema（`~/.ropad/ropad.sqlite`）

启动时自动创建 `~/.ropad/` 目录并开启 `PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA foreign_keys = ON;`：

```sql
CREATE TABLE IF NOT EXISTS settings (
    key   TEXT PRIMARY KEY,
    value TEXT NOT NULL
);
-- 关键键：
-- 'theme' -> 当前主题名称（默认跟随系统明暗取 'Catppuccin Mocha' 或 'Catppuccin Latte'）
-- 'total_inserted_cards' -> 累计粘贴新增卡片总数（整数字符串，每满 10 的倍数触发备份）

CREATE TABLE IF NOT EXISTS cards (
    id              INTEGER PRIMARY KEY AUTOINCREMENT,
    created_at_ms   INTEGER NOT NULL,
    updated_at_ms   INTEGER NOT NULL,
    current_version INTEGER NOT NULL DEFAULT 1,
    char_count      INTEGER NOT NULL,           -- Unicode 标量字符数（chars().count()），定长列前置加速启动元数据扫描
    newline_count   INTEGER NOT NULL,
    is_deleted      INTEGER NOT NULL DEFAULT 0, -- 软删除标记：0 显示，1 隐藏（物理数据永不删除）
    deleted_at_ms   INTEGER,
    preview_head    TEXT    NOT NULL,           -- 前 4096 个 Unicode 字符切片，供折叠态按需加载
    current_content TEXT    NOT NULL,
    draft_content   TEXT                        -- 编辑态未提交草稿，finish_edit 后一律置 NULL
);

CREATE INDEX IF NOT EXISTS idx_cards_visible_order ON cards(is_deleted, created_at_ms ASC, id ASC);

CREATE TABLE IF NOT EXISTS card_versions (
    id            INTEGER PRIMARY KEY AUTOINCREMENT,
    card_id       INTEGER NOT NULL REFERENCES cards(id),
    version_num   INTEGER NOT NULL,
    content       TEXT    NOT NULL,
    created_at_ms INTEGER NOT NULL,
    UNIQUE(card_id, version_num)
);

-- SQLite FTS5 trigram 全文索引：原生支持中英文、代码与 Markdown 符号的任意子串高速检索
CREATE VIRTUAL TABLE IF NOT EXISTS cards_fts USING fts5(
    current_content,
    content='cards',
    content_rowid='id',
    tokenize='trigram'
);

CREATE TRIGGER IF NOT EXISTS trg_cards_ai AFTER INSERT ON cards BEGIN
    INSERT INTO cards_fts(rowid, current_content) VALUES (new.id, new.current_content);
END;

CREATE TRIGGER IF NOT EXISTS trg_cards_au AFTER UPDATE OF current_content ON cards BEGIN
    INSERT INTO cards_fts(cards_fts, rowid, current_content) VALUES ('delete', old.id, old.current_content);
    INSERT INTO cards_fts(rowid, current_content) VALUES (new.id, new.current_content);
END;
```

- **搜索策略**：仅在 `is_deleted = 0` 的可见卡片中匹配，结果严格按 `created_at_ms ASC, id ASC` 正序返回。分流长度一律按 **Unicode 标量字符数（`query.chars().count()`）** 计算：当 `>= 3` 个字符时，将查询词转义为 FTS5 双引号短语字面量（`format!("\"{}\"", q.replace('"', "\"\""))`，防止 `-`、`"`、`:`、`AND` 等代码符号触发 FTS5 语法错误）走 `cards_fts` `trigram` 索引关联 `cards.is_deleted = 0` 毫秒级匹配；当为 `1~2` 个字符（如单/双字中文 `"主题"`）时自动走 `is_deleted = 0 AND INSTR(LOWER(current_content), LOWER(?1)) > 0`（或 Rust 侧 Unicode 大小写不敏感匹配）并在卡片渲染视图中按 UTF-16 区间高亮命中片段，兼顾极速与中日英 100% 召回率。

### 6.3 几十万行虚拟化与按需加载策略
1. **启动轻量索引加载**：启动时**不把所有卡片的完整正文读入内存**，仅单次顺序扫描加载每张卡片的轻量元数据（`CardMeta { id, created_at_ms, current_version, char_count, newline_count }`，每张卡仅 32 字节；5 万张卡片 / 50 万行仅占 `~1.6 MB` 内存）。
2. **两级按需加载（LRU 缓存）**：
   - 折叠态视口内的卡片（~15 张）仅按 `id` 批量读取 `preview_head`（最多前 `4096` 字符，足以填满任何宽屏的 10 个视觉折行），并用 LRU 缓存最近访问的 256 张预览。
   - 仅当某张卡片进入 `ExpandedView` 或 `ExpandedEdit`（或点击 `[拷贝]` 且 `char_count > 4096`）时，才按 `id` 从 SQLite 按需加载完整 `current_content`。
3. **动态宽度高度索引（Fenwick Tree）**：
   - 初始与窗口宽度变化时，视口外卡片使用宽度感知的 `O(1)` 视觉行估算器：`est_lines = min(10, max(newline_count + 1, ceil(char_count / chars_per_visual_line(window_width))))` 初始化树状数组。
   - 视口内卡片经 TextKit `NSLayoutManager` 实测出精确高度后，在 `O(log N)` 时间内更新树状数组差值；滚动与窗口缩放时锁定视口顶部卡片的相对像素偏移，而在切换点击另一张卡片导致上方旧展开卡收起时，则**以当前被点击的目标卡片为滚动锚点**（手动收起顶部滚出视口的超长卡时自动滚回该卡顶部），确保任何场景下均不跳屏迷失位置。
   - 处于 `ExpandedView` 或 `ExpandedEdit` 的唯一活跃 `CardCellView` 在列表内独立钉住（`O(1)` 单实例），滚出视口外时不放入复用池回收，防止卸载活跃 `NSTextView` 导致失焦或打断输入法。

### 6.4 每 10 张卡片自动全量备份（`~/Documents/ropad.sql.gz`）
- 每次通过粘贴新增卡片时，在同一 SQLite 事务内递增 `settings.total_inserted_cards`。
- 当 `total_inserted_cards > 0 && total_inserted_cards % 10 == 0` 时，向后台备份工作线程发送信号。
- 备份线程开启 SQLite 一致性只读快照事务，生成包裹在 `BEGIN TRANSACTION; ... COMMIT;` 内的幂等可导入 SQL 脚本：先按依赖逆序 `DROP TRIGGER / TABLE IF EXISTS`，再创建并导出 `settings`、`cards`、`card_versions` 全部记录（所有文本字面量编码为无损 `CAST(X'<UTF-8 hex>' AS TEXT)`，彻底规避 `\0`、`\r\n` 与引号在 `sqlite3` 导入时的截断损坏），**最后**创建 `cards_fts` 与同步触发器并执行 `INSERT INTO cards_fts(cards_fts) VALUES('rebuild');`。脚本经 `flate2::write::GzEncoder` 流式压缩写入 `~/Documents/.ropad.sql.gz.tmp`，调用 `File::sync_all()` 刷盘后通过 `std::fs::rename` 原子覆盖 `~/Documents/ropad.sql.gz`。

### 6.5 内置 `dorat` 最常用 10 款主题

直接提取 `/Users/dfbb/Sites/apps/dorat` 精选表中的 10 款最常用主题（7 暗 + 3 亮），并复用 `dorat` 的 `derive_chrome_palette` 线性空间对比度算法派生顶栏、卡片背景、悬浮边框、代码块底色与强调色：

| 序号 | 主题名称 | 明暗 | 背景 (`bg`) | 前景 (`fg`) | 强调 (`accent`) | 代码 (`code`) | 警示 (`danger`) | 选区 (`sel_bg`) |
| :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- | :--- |
| 1 | `Catppuccin Mocha`（暗默认） | Dark | `#1e1e2e` | `#cdd6f4` | `#89b4fa` | `#a6e3a1` | `#f38ba8` | `#f5e0dc` |
| 2 | `Catppuccin Latte`（亮默认） | Light | `#eff1f5` | `#4c4f69` | `#1e66f5` | `#40a02b` | `#d20f39` | `#dc8a78` |
| 3 | `TokyoNight` | Dark | `#1a1b26` | `#c0caf5` | `#7aa2f7` | `#9ece6a` | `#f7768e` | `#33467c` |
| 4 | `TokyoNight Day` | Light | `#e1e2e7` | `#3760bf` | `#2e7de9` | `#587539` | `#f52a65` | `#99a7df` |
| 5 | `Dracula` | Dark | `#282a36` | `#f8f8f2` | `#bd93f9` | `#50fa7b` | `#ff5555` | `#44475a` |
| 6 | `Gruvbox Dark` | Dark | `#282828` | `#ebdbb2` | `#458588` | `#98971a` | `#cc241d` | `#665c54` |
| 7 | `Nord` | Dark | `#2e3440` | `#d8dee9` | `#81a1c1` | `#a3be8c` | `#bf616a` | `#eceff4` |
| 8 | `Rose Pine` | Dark | `#191724` | `#e0def4` | `#9ccfd8` | `#31748f` | `#eb6f92` | `#403d52` |
| 9 | `Solarized Dark` | Dark | `#002b36` | `#839496` | `#268bd2` | `#859900` | `#dc322f` | `#073642` |
| 10 | `Solarized Light` | Light | `#fdf6e3` | `#657b83` | `#268bd2` | `#859900` | `#dc322f` | `#eee8d5` |

切换主题后立即写入 `~/.ropad/ropad.sqlite` 的 `settings` 表，实时刷新窗口外观、所有可见卡片富文本配色与 `16×16` 像素图标配色，并在下次启动时自动恢复。

---

## 7. 留给实现阶段自主决定的工程细节（Left to the Builder）

- 窗口默认初始尺寸（如 `760×820 pt`，最小宽度 `420 pt`）、卡片圆角与内边距具体像素数值。
- 字体栈回退顺序（正文默认系统 `SF Pro` / `PingFang SC`，代码块与编辑态默认 `JetBrains Mono` / `SF Mono` / `Menlo` + `PingFang SC`）。
- 卡片标题时间戳显示格式（默认采用清晰易读的本地时间 `YYYY-MM-DD HH:MM:SS`，若有历史修改显示小字 `v2` / `v3` 标签）。
- 应用打包脚本 `scripts/package-macos.sh` 与应用图标 `.icns`（同样采用统一的日式像素记事本风格制作）。
