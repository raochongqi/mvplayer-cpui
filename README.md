# mvplayer-cpui

mvPlayer 在 **CPUI 0.4.3** 上的重写版：最多同时播放 4 路视频，界面全部由 CPUI 原生控件绘制（工具栏、下拉、滑块、标签页、对话框、通知、开关、输入框），libmpv 负责解码并把当前帧软渲染到内存，CPUI 负责全部界面、位图合成与上屏。运行时不创建 GPU 上下文（Linux 旧版 libmpv 的回退路径除外，见 §4.2）。

被重写的旧版位于 `F:/programing/mvplayer-gpui`（GPUI + wgpu 渲染，原样保留未改动）；本工程独立，不依赖 GPUI/wgpu。

## 1. 结论

- 四路 1080p 稳定 30fps 已在 **Windows 本机和麒麟 V10 SP1 虚拟机** 上通过（3 次 × 12s，全部丢帧 0，最慢一路均 ≥ 29fps）；四路 720p 窗口、四路竖屏、单路 1080p 同样通过。
- 四路 4K 源未达到 30fps（Windows 最慢一路 26.03fps，麒麟 18.17fps），与旧 GPUI 版和此前 CPUI+FFmpeg 的结论一致；该用例只记录，不作为通过条件。
- 相比 GPUI 版：去掉 wgpu-hal 补丁与 `assets.rs`，窗口由 CPUI 直接呈现在 X11（wl_shm）/Windows（DXGI flip-model）上；麒麟自带的 libmpv 0.32 没有软件渲染 API，需随程序附带较新的 `libmpv.so.1`（本仓库 `dist/linux-x86_64/` 附自建 0.34.1）。
- 未做 git 提交；是否提交、是否替换旧工程由你决定。

## 2. 功能（与旧版对等）

| 功能 | 说明 |
|---|---|
| 四路 + 七布局 | 独占 / 左右双列 / 上下双列 / 左一右二 / 左二右一 / 左上三格 / 四宫格；仅当 `valid_for(路数)` 时可用；装/卸后自动回到合法默认布局，槽位前移 |
| 分隔带 | 5px，拖动范围 0.1–0.9；对当前布局再次点击布局按钮或按同一数字键，分隔比例复位为两轴 0.5；播放、暂停、EOF 时拖动分隔带或缩放窗口都会按新窗格尺寸重绘当前帧；竖带全高；横带在 TwoH/ThreeQ/Four 全宽，在 ThreeL 只覆盖右列、ThreeR 只覆盖左列；交叉点按下后按实际拖动方向锁定竖带或横带；ThreeQ 右下空位 |
| 每路 HUD | 时间 `clock(pos) / clock(dur)`、进度滑块（拖动时不被 200ms tick 覆盖，松开才 seek）、档位下拉、−/播放暂停/＋、倍速下拉、移除 |
| 工具栏 | 打开视频、历史（带条数）、7 个布局按钮；全局 «/档位/»（下拉读取设置中的跳转档位，«/» 按当前选中档位跳转）、全部暂停/播放；全局倍速、叠加 −/步长/＋/徽标、设置 |
| 底栏 | 空/已暂停/播放中状态 + 基线/叠加后倍率列表 + 含当前 ←/→ 档位的快捷键提示 |
| 键盘 | Space 全部暂停/继续；1–7 切布局（无效静默，按当前布局对应数字同样复位分隔比例）；←/→ 全局按当前选中档位跳转：短按在抬起时跳一次，按住 ≥500ms 后每 500ms 跳一次；Esc 关通知/面板、取消按住；面板/通知打开时全局键不生效 |
| 打开视频 | 应用内文件面板：主目录起、隐藏点文件、只列 mkv/mp4/webm/mov/avi（大小写不敏感）、目录在前按名称升序、整行点击进目录、文件行点选/勾选、已选数+合计大小、按路径序打开，超 4 路逐个通知「已是 4 路」 |
| 系统拖放 | 根窗口任意位置接收，不过滤扩展名，按顺序进空槽 |
| 播放控制 | 单路播放/暂停（EOF 后从头重播）、±档位、进度 seek、全局 «/»（用全局当前档位）、全部暂停/继续、全局倍速（10 档预设）、单路倍速（settings.rates）、叠加倍率（步长 0.1/0.25/0.5/1.0，范围 −0.5..7.5，有效倍率 clamp(base+overlay, 0.5, 8.0)） |
| 设置面板 | 倍速列表、跳转档位（逗号/中文逗号/空格切分，空回落默认；保存后同时出现在每路与全局档位下拉里，当前值不在列表时仍保留并显示）、播放历史开关、历史组合等待 0–600 秒校验、恢复默认、取消不保存、保存后生效 |
| 播放历史 | 键 `path|size|mtime`；5s 存盘 + 单路/全部暂停、移除、恢复组合、退出时保存；尾部 5s 内不续播；按更新时间倒序，上限 200；面板「继续」/「清除历史」 |
| 历史组合 | 布局+有序文件在等待秒数内不变则记住（最多 100，独立于 history 开关，0 关闭）；恢复前先记住当前组合；文件缺失禁止恢复并提示；缺失文件标「缺失」 |
| 通知 | CPUI 原生 dialog；校验失败叠在面板之上；「确定」/Esc/scrim 关闭 |
| 持久化 | 退出时停 worker、join、刷新状态、保存历史与组合；平台数据目录（Windows `%APPDATA%`/Linux `$XDG_CONFIG_HOME` 下的 `mvPlayer/`） |
| 环境变量 | `MVPLAYER_LIBMPV`、`MVPLAYER_AO`、`MVPLAYER_OPEN`（`;` 分隔）、`MVPLAYER_PANEL`（files/history/settings）全部保留 |

### 2.1 与旧版的有意差异

1. **面板与通知改为 CPUI 原生 `ui.dialog`**（按你“能原生尽量原生”的要求）：整窗模态 + 焦点陷阱，固定宽 512（旧版文件 760×480、历史 720×480、设置 560×380 的自绘卡片取消）。面板/通知打开时不再响应空格/数字/左右键（旧版文件面板打开时空格仍生效）；Esc/scrim 关闭由框架完成。
2. **布局图标用 CPUI 内置图标近似**：One→WindowMaximize、TwoV→Compare、TwoH→SingleColumn、ThreeL→PanelRight、ThreeR→Sidebar、ThreeQ→SplitView、Four→Modules。
3. **期间修正**：设置面板文案改为与行为一致（“点击保存后生效”、倍速“出现在每路倍速下拉里”、跳转档位“出现在每路与全局档位下拉里”）；`history=false` 时「清除历史」也会落盘清空。
4. 新窗口默认 `min_size(720, 480)`；窗口逻辑尺寸可由 `MVPLAYER_WINDOW` 覆盖（默认 1280×800）。
5. Linux 默认给 libmpv 设置 `sws-fast=yes`、`vd-lavc-threads=2`（仅 Linux，Windows 不带），`MVPLAYER_MPV_OPTS` 可覆盖；这是麒麟 VM 达 30fps 的关键。
6. 新增统计探针（`MVPLAYER_STATS`）与 bench 脚本（`bench/`）。

## 3. 架构

```
libmpv (每路一个 handle，各自解码/音频/时钟)
   │  MPV_RENDER_API_TYPE_SW：bgr0 -> RGBA8（alpha=255）
   │  Linux + 旧版 libmpv 无 SW API 时回退 EGL/OpenGL 离屏 FBO 回读
   ▼
每路一个渲染线程（mvplayer-render-{slot}，16ms 周期，render_update 有新帧才渲染；目标尺寸变化时即使暂停/EOF 也强制重绘缓存帧）
   │  写入该路 latest-frame 邮箱（覆盖旧帧即 dropped++）
   ▼
CPUI App::update（pacer Waker 每 16.67ms 唤醒）：取最新帧 -> Bitmap::from_rgba（Arc 共享零拷贝）
   │  AppState::ui 用 ui.image(&bitmap).size(逻辑宽, 逻辑高) 1:1 绘制，旧尺寸帧超出窗格时按比例限幅
   ▼
CPUI 纯 CPU 布局/光栅化/合成 -> 平台上屏（Windows DXGI flip-model，Linux X11 shm）
```

- 渲染目标 = 窗格 Contain 内框（物理像素），取偶、下限 2、上限 3840×2160；libmpv 直接缩放到目标尺寸，CPUI 端正常 1:1 绘制，目标变化后仍持有旧尺寸位图时按比例限幅，不超出窗格。
- `App::update()` 里做取帧、200ms 状态 tick、5s 历史保存、组合观察、按住轮询；`App::ui()` 只读状态并绘制。CPUI 一帧内可能跑两次 ui，所有副作用只在 `update()` 或控件结果里发生。
- 键盘：CPUI 只有按下事件；←/→ 的按住/抬起由 `device_query 4.0.1` 在 `update()` 中轮询物理键实现（`keypoll.rs`），不支持查询的平台退化为按下即跳一次。
- 全部界面使用 CPUI 原生容器、`ui.select`、`ui.slider`、`ui.tabs`、`ui.checkbox`、`ui.switch`、`ui.text_input`、`ui.button`、`ui.dialog`、`ui.toast` 与 `ui.image`；舞台分隔带是 5px overlay 色带 + 命中测试，没有 canvas 自绘。

### 3.1 模块

| 文件 | 说明 |
|---|---|
| `src/main.rs` | 入口；Linux 把 log 打到 stderr，Windows release 隐藏控制台 |
| `src/lib.rs` | 模块导出 |
| `src/app.rs` | `AppState`（对应旧 AppView）、`impl App`（`ui`/`update`/`Drop`）、槽位/播放/历史/组合/设置/按键驱动的全部状态迁移、pacer、启动与收尾 |
| `src/app_ui.rs` | 纯 CPUI 绘制：工具栏、舞台/窗格/HUD、分隔带、文件/历史/设置 dialog、通知、全局键盘与拖放 |
| `src/video.rs` | `RenderState` 邮箱与每槽渲染线程；帧任务发布/撤销 |
| `src/player.rs` | libmpv 动态加载与封装；`render_rgba(w,h,force)`；SW 路径与 Linux GL 回退统一输出 RGBA |
| `src/mpv_gl.rs` | 仅 Linux：旧版 libmpv 的 EGL/GLES 离屏 FBO 渲染 + `glReadPixels`；按线程复用 EGL 上下文 |
| `src/keypoll.rs` | `device_query` 轮询 ←/→ 物理状态 + 按住状态机 `HoldState` |
| `src/theme.rs` | 把旧版配色常量映射到 CPUI `Theme` |
| `src/stats.rs` | `MVPLAYER_STATS` 统计（ui 帧率、layout/paint/total 耗时、每路位图构建与丢帧）与 JSON 报告 |
| `src/files.rs` | 文件面板的目录读取/过滤/排序/选择状态（新增，带单测） |
| `src/layout.rs` `model.rs` `combination.rs` `storage.rs` | 从旧版复用的框架无关模块（布局/倍率/组合观察/设置与历史存储），逻辑不变 |

复用模块连同旧版 18 个单测一起保留；新增 `files.rs`、`keypoll.rs`、`video.rs`、`app_ui.rs` 的 RGBA 转换、强制重绘判断、按住连跳档位、档位下拉与显示限幅、清空目标丢弃信箱帧、移除任务释放播放器引用等测试，`cargo test --release` 共 40 项通过。

## 4. 构建与运行

### 4.1 Windows

```powershell
cd F:/programing/mvplayer-cpui
cargo build --release
# libmpv-2.dll 放在 exe 同目录（本机从 F:/programing/mvplayer-gpui/dist/ 复制到 target/release/），或设置 MVPLAYER_LIBMPV
./target/release/mvplayer-cpui.exe
```

默认打开 1280×800 逻辑像素居中窗口（本机 150% 缩放即 1920×1200 物理）；`MVPLAYER_WINDOW=1280x720` 可指定逻辑尺寸。Windows 上 libmpv 走软件渲染 API（`bgr0`，在拷贝时转 RGBA），不需要 OpenGL/EGL 回退。

### 4.2 Linux / 麒麟

```bash
# 构建（本机使用的可复用镜像：Ubuntu 20.04 + Rust 1.100.1，镜像本身不在仓库内）
docker run --rm -v F:/programing/mvplayer-cpui:/work -w /work \
  -e CARGO_TARGET_DIR=/work/target/linux-build \
  mvplayer-linux-focal-env:rust-1.100.1 cargo build --release --bin mvplayer-cpui
# 产物：target/linux-build/release/mvplayer-cpui
```

或直接使用已归档的 `dist/linux-x86_64/mvplayer-cpui` + `dist/linux-x86_64/libmpv.so.1`（本机编译产物，未提交 git）。

**libmpv 版本要求**：Linux 需要带 `MPV_RENDER_API_TYPE_SW` 的 libmpv（≥ 0.33，本机自建 0.34.1）。程序按 `MVPLAYER_LIBMPV` → exe 同目录的 `libmpv.so.2` / `libmpv.so.1` / `libmpv.so` → 系统库 的顺序加载。麒麟 V10 SP1 系统库是 0.32.0，没有软件渲染 API，程序会打印一条提示并回退 EGL/OpenGL 离屏渲染；该路径可用但很慢（本 VM 四路约 21–25fps，且大量 `Failed to open device` 日志），性能验收不能走它。

自建 libmpv 0.34.1（在 Ubuntu 20.04 容器内）：

```bash
# 依赖开发包：libavcodec-dev libavformat-dev libavutil-dev libswscale-dev
#             libswresample-dev libavfilter-dev libass-dev
# 源码 mpv 0.34.1，然后：
python3 ./bootstrap.py
./waf configure --prefix=/opt/mpv-0.34.1 \
  --enable-libmpv-shared --disable-manpage-build --disable-html-build \
  --disable-pdf-build --disable-debug-build
./waf build -j8 && ./waf install
cp /opt/mpv-0.34.1/lib/libmpv.so.1.109.0 <exe目录>/libmpv.so.1
```

部署到麒麟：

```bash
scp mvplayer-cpui libmpv.so.1 kylin@<host>:/home/kylin/mvplayer-cpui-test/
chmod 775 /home/kylin/mvplayer-cpui-test/mvplayer-cpui
chmod 755 /home/kylin/mvplayer-cpui-test/libmpv.so.1
sudo kysec_set -n exectl -v trusted /home/kylin/mvplayer-cpui-test/mvplayer-cpui
sudo kysec_set -n exectl -v trusted /home/kylin/mvplayer-cpui-test/libmpv.so.1
```

麒麟的 kysec 执行控制会拦截未信任的 exe 和 .so，未执行上面两条 `kysec_set` 时程序会静默加载系统 libmpv 0.32（日志显示 mpv 0.32.0 并回退 GL）。运行时需要 `DISPLAY=:0` 与 Xauthority；VM 上若无音频设备可设 `MVPLAYER_AO=null`。

### 4.3 环境变量

| 变量 | 作用 |
|---|---|
| `MVPLAYER_LIBMPV` | 指定 libmpv 库文件路径 |
| `MVPLAYER_AO` | 传给 libmpv 的 `ao`（如 `null`） |
| `MVPLAYER_OPEN` | 启动时打开的视频路径，`;` 分隔，按序进空槽 |
| `MVPLAYER_PANEL` | 启动时打开面板：`files` / `history` / `settings` |
| `MVPLAYER_WINDOW` | 初始窗口逻辑像素尺寸 `WxH`（默认 1280×800） |
| `MVPLAYER_MPV_OPTS` | 追加/覆盖 libmpv 选项，`name=value` 用 `;` 分隔（逐项 `mpv_set_option_string`，在 Linux 默认项之后应用） |
| `MVPLAYER_MPV_LOG` | libmpv 日志文件路径 |
| `MVPLAYER_RUN_SECONDS` | 运行指定秒数后自动退出（bench 用） |
| `MVPLAYER_STATS` | 退出时写统计 JSON 到该路径（bench 用） |
| `MVPLAYER_GL_TRACE` | 仅 Linux GL 回退：输出各阶段耗时 |

### 4.4 统计报告（MVPLAYER_STATS）

JSON 字段：`mode:"mvplayer"`、`window_logical`、`window_px`、`scale_factor`、`run_s`、`ui_frames`、`ui_frames_per_s`、`cpui_layout_ms`/`cpui_paint_ms`/`cpui_total_ms`（mean/p95/max，来自 CPUI `FrameTiming`）、`panes[]`（`slot`、`path`、`bitmap_px`、`produced`、`consumed`、`dropped`、`shown`、`shown_fps`、`span_s`、`first_frame_ms`、`interval_ms{p50,p95,max}`、`bitmap_builds`、`bitmap_build_us_mean/max`、`error`）、`pane_shown_fps_min/mean/max`、`pane_shown_total`、`pane_dropped_total`、`bitmap_build_count`、`error`。

- `shown_fps = (shown - 1) / (末帧时刻 - 首帧时刻)`；`dropped` = 邮箱已有未取帧被新帧覆盖（UI 慢于 30fps 生产者才会出现）。生产者本身低于 30fps 时表现为 `dropped=0` 但 `shown_fps` 低。
- 10s 片源在 12s 采样中播到结尾后 `keep-open` 停尾帧，`shown_fps` 只按首末帧跨度计，不把静止期算进去。
- CPUI 的 layout/paint/total 耗时需 `ui.profile_frames(true)` 采集，片内环形缓冲 120 条，按时间戳去重累计。

## 5. 性能结果

测试口径与 `projects/cpui-4k-player` 四路测试一致：每组 3 次 × 12s，`MVPLAYER_STATS` 统计，外部脚本 100ms 采样进程 CPU 与峰值工作集；通过条件 `exit=0`、窗口尺寸匹配（麒麟允许高度 75%–100%，因窗口管理器把 1920×1080 请求限制在 1920×996）、每路 `dropped=0`、最慢一路 `shown_fps ≥ 29`。

### 5.1 Windows（i7-12650H / RTX 4060 Laptop / 2560×1440 150%）

用例源文件（`F:/programing/temp_project/projects/test_video`）：four-1080 = 1080p 10/20/30/10s；single-1080 = 1080p 30s；four-720-window = 4×720p 10s；four-vertical = 4×竖屏 15s；four-4k = 4×4K 10s。完整数据：`bench/results/summary.csv`、`bench/results/raw.json`。

| 用例 | 窗口物理 | 结论 | 最慢一路 fps（最差运行） | 平均每路 fps | 丢帧合计（最大） | CPUI ui/s | paint 均值 | paint p95 | total 均值 | CPU 均值 / 峰值 | 峰值 WS | 首帧最大（均值） |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| four-1080（四路 1080p） | 1920×1080 | **stable30** | 29.896 | 29.993 | 0 | 59.82 | 6.00ms | 12.32ms | 6.85ms | 10.53% / 25.6% | 480.9MB | 496ms |
| four-720-window（四路 720p→960×540 窗） | 960×540 | **stable30** | 29.755 | 29.876 | 0 | 59.83 | 1.24ms | 2.71ms | 1.65ms | 3.76% / 23.42% | 309.7MB | 340ms |
| four-vertical（四路竖屏） | 1920×1080 | **stable30** | 29.912 | 30.000 | 0 | 59.82 | 6.25ms | 11.78ms | 7.04ms | 11.00% / 26.99% | 484.0MB | 613ms |
| single-1080（单路 1080p） | 1920×1080 | **stable30** | 30.086 | 30.114 | 0 | 59.82 | 6.04ms | 10.94ms | 6.69ms | 7.39% / 27.46% | 189.6MB | 341ms |
| four-4k（四路 4K→960×540 窗格） | 1920×1080 | not_stable | 26.034 | 27.705 | 0 | 59.66 | 7.11ms | 17.38ms | 8.03ms | 22.62% / 49.4% | 1125.5MB | 1035ms |

### 5.2 麒麟 V10 SP1 虚拟机

环境：Kylin V10 SP1，内核 5.4.18-110-generic，QEMU 4 vCPU（QEMU Virtual CPU 2.5+，无 AVX）、7.8GB 内存、Virtio GPU（virgl），libmpv 0.34.1（exe 同目录）、`MVPLAYER_AO=null`；1920×1080 桌面，桌面缩放 1.0。1920×1080 请求被窗口管理器限制为 1920×996。完整数据：`bench/results-kylin/summary.csv`、`bench/results-kylin/raw.json`。

| 用例 | 窗口（实际） | 结论 | 最慢一路 fps（最差运行） | 平均每路 fps | 丢帧合计（最大） | CPUI ui/s | paint 均值 | paint p95 | total 均值 | CPU 均值 / 峰值 | 峰值 RSS | 首帧最大（均值） |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| four-1080（四路 1080p） | 1920×996 | **stable30** | 29.542 | 29.841 | 0 | 58.96 | 4.69ms | 11.91ms | 6.36ms | 28.85% / 70.33% | 338.8MB | 264ms |
| four-720-window（四路 720p→960×540 窗） | 960×540 | **stable30** | 29.465 | 29.628 | 0 | 59.69 | 1.04ms | 2.65ms | 1.83ms | 14.14% / 67.59% | 219.0MB | 143ms |
| four-vertical（四路竖屏） | 1920×996 | **stable30** | 29.950 | 30.067 | 0 | 59.00 | 4.46ms | 10.85ms | 6.08ms | 31.56% / 76.4% | 339.9MB | 173ms |
| single-1080（单路 1080p） | 1920×996 | **stable30** | 30.042 | 30.096 | 0 | 59.63 | 2.98ms | 7.83ms | 3.75ms | 12.41% / 33.88% | 160.9MB | 167ms |
| four-4k（四路 4K） | 1920×996 | not_stable | 18.170 | 20.452 | 0 | 57.02 | 3.92ms | 14.29ms | 6.34ms | 62.89% / 100% | 851.0MB | 454ms |

说明：

- 麒麟 4 个 vCPU 上四路 1080p 每路位图 958×456，CPU 均值约 29%（16 线程口径的 Windows 是 10.5%，两者核数不同不可直接比较）；最慢一路出现在 10s 片源（EOF/循环边界抖动），20s/30s 源接近 30.0。
- 麒麟结果依赖三件事：自建 libmpv 0.34.1（SW 渲染 API）、Linux 默认 `sws-fast=yes`、`vd-lavc-threads=2`。用系统 libmpv 0.32 走 EGL/GL 回退时四路约 21–25fps（未达 30）。
- 手动交互验证（麒麟，1920×1080 桌面、1280×720 窗）：四路画面与 HUD 正常；Space 暂停后 1.2s 两张截图 SHA256 相同（像素差 0），恢复后画面变化；数字键切布局生效；设置/文件面板原生 dialog 渲染正常；每次退出码 0。截图用 `ffmpeg -f x11grab`，该运行非性能采样。
- 四路 4K 在 VM 上 CPU 饱和、最慢 18fps；Windows 为 26fps。属于未达成项，仅记录。

### 5.3 性能口径局限

- 结果是“libmpv 软渲染到窗格尺寸 + CPUI 1:1 位图”的整条链路，不是 CPUI 单独缩放大图的性能；CPUI 布局+绘制在 Windows 约 6–7ms/帧、麒麟约 4–6ms/帧。
- 未测 GPU 硬解（`hwdec=auto-safe` 在本机更慢且依赖驱动）；未与旧 GPUI 版做同机同片源的同口径对比；未测 seek/倍速/音频开启时的性能。

## 6. bench 脚本

- `bench/bench.ps1`：Windows 正式测试（`-Runs 3 -Seconds 12`，可用 `-Only` 选用例），输出 `summary.csv`、`raw.json`、每次运行的 `*.json` 与 `*.stderr.txt`。
- `bench/bench-vm.sh`：麒麟内运行（纯 bash+awk，`/proc` 采样），输出 `runs.tsv` 与每轮 JSON；在 VM 上以 `bash -s` 管道或 scp 后执行，避免 CRLF。
- `bench/summarize-vm.ps1`：把 VM 的 `runs.tsv` + JSON 汇总成与 Windows 同列的 `summary.csv`/`raw.json`。

## 7. 测试与验证

- `cargo test --release`：40 项通过（原 18 项 + `files`/`keypoll`/`stats`/RGBA 转换等新增 + 水平分隔带范围与交叉点双轴拖动测试 + 键盘自动重复不重置连跳计时 + 目标尺寸变化才强制重绘 + 按住连跳使用当前传入档位 + 档位下拉当前值兜底与位图限幅 + 清空目标丢弃信箱待消费帧 + 失去任务后释放播放器引用并重置重绘尺寸）。
- Windows：bench 自动运行校验窗口物理尺寸、`dropped=0`、fps；交互未见 Windows 手动键盘/对话框专项记录，建议首次使用时确认。
- 2026-12-27 Windows 无窗口 libmpv 验证（临时程序）：暂停与 EOF 后无新帧时，新尺寸 `render_rgba(..., false)` 返回 `None`，`render_rgba(..., true)` 返回新尺寸 RGBA，随后 `..., false` 再次返回 `None`（1080p 测试片源：640×360→1280×720→320×180）。
- 2026-12-27 Windows release 真实窗口验证：四路片源四宫格在 EOF 暂停态下拖动竖中缝后，各窗格按新尺寸重排；用户手动确认拖动与全局跳转时间设置正常。
- 2026-12-27 Windows 无窗口释放验证（临时程序，真实 libmpv 与渲染线程）：1080p 片源播放并产出 640×360 首帧后移除唯一任务并丢弃本地引用，10ms 内 `Weak<MpvPlayer>` 归零，渲染线程正常退出；对应 `clear_target`、`bind_active` 的单测同时覆盖信箱帧清空与引用释放。
- 2026-12-27 Windows release 真实窗口移除验证（修复后，1080p 10s 片源）：启动空闲约 37MB；播放中（约 00:02，183.8MB / 46 线程 / 485 句柄）与 EOF 暂停态（152.8MB / 51 线程 / 492 句柄）移除后窗格回到“空位 · 拖入视频”，进程稳定在约 96–97MB / 19 线程 / 386–388 句柄（EOF 首轮空闲回收后曾降至 59.1MB / 21 线程 / 391 句柄）；连续三轮播放→移除后内存不再增长，mpv 音频/解码线程已退出。
- 麒麟：bench 3×12s + 手动交互/视觉验证（见 §5.2）；2026-12-27 另用 xdotool 驱动指针 + 截图色带位置扫描验证：四宫格横带 564–568→464–468、竖带 958–962→878–882；左一右二横带只在右列（564–568→464–468）；左二右一横带只在左列（564–568→644–648）；悬停设置按钮 1s 后 tooltip「设置」显示在窗格画面之上。
- tooltip/浮层验证（2026-12-27，麒麟，1280×720 窗）：全部 tooltip 统一延迟到根容器末尾声明后，覆盖上/下排、左/右列的 HUD 播放、前进、移除、档位、倍速 tooltip 均完整显示（28px 高），上排的盖在下排窗格上沿之上，下排的盖在底栏之上；工具栏布局（单路有效项「独占（1）」）与设置 tooltip 完整；HUD 档位/倍速下拉在上排、下排、左列完整展开，不被其他窗格遮挡。未悬停的 HUD 控件与工具栏全局/叠加按钮使用同一收集与声明路径。
- 方向键验证（2026-12-27 修复后，麒麟 VM，单路 30s 片源）：短按 → 从 00:06 跳到 00:17，短按 ← 回到 00:08，按住 1.2s 连续跳档到片尾（HUD 00:30/00:30，mpv 日志 `Run command: seek` 目标 29.5s）。修复前 `HoldAction` 只传方向 ±1，被当作毫秒传给 seek，键盘实际只跳 ±1ms；已改为 `dir * HOLD_STEP_MS`（±10000ms）并更新单测。
- Windows 按住验证（用户 2026-12-27 确认）：此前 CPUI 在 Windows 会把键盘自动重复的每次按下都交给应用，处理函数反复重设 500ms 计时，导致按住期间不连跳、松手才跳一次；已让同方向的重复按下不重置计时，Windows 重建后按住连续跳转正常。
- 未做：DPI 非 100% 的 Linux 验证、Wayland 纯会话验证、拖放的自动化验证；Windows 交互仅按本次改动做定向验证，未做完整自动化交互回归。

## 8. 限制与后续

- 麒麟系统库 libmpv 0.32 无法软件渲染，性能验收必须带自建 libmpv 0.34.1；分发时请把 `libmpv.so.1` 与 exe 放同目录。
- CPUI 0.4.3 无视频/GPU 子图层 API；若将来出现，只替换“位图 → 画面”一段。
- 纯 Wayland 下 `device_query` 可能取不到物理键状态，←/→ 退化为按下即跳；X11 与 Windows 正常。
- 面板/通知为 CPUI 原生模态 dialog，打开时全局快捷键不生效（与旧版差异，见 §2.1）。
- 4K 四路未达 30fps。

## 9. 相关文件

- 设计稿：`.docs/DESIGN.md`（含实现后记）
- 单路/FFmpeg CPUI 4K 测试：`F:/programing/temp_project/projects/cpui-4k-player`
- 旧版：`F:/programing/mvplayer-gpui`（未改动）
