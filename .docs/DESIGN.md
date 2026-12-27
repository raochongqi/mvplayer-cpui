# mvplayer CPUI 重写方案（设计稿）

- 状态：已实现并完成 Windows/麒麟性能与交互验证（2026-12-27）；实现后记见文末
- 日期：2026-12-26
- 目标工程目录（建议）：`F:/programing/mvplayer-cpui`（新 crate；旧工程 `F:/programing/mvplayer-gpui` 保持只读不动）
- 依据：逐文件只读盘点旧版 GPUI 工程（12 个源文件）、逐模块只读盘点 CPUI 0.4.3 源码（cargo registry 本地副本）、以及本机 CPUI 四路播放实测（`F:/programing/temp_project/projects/cpui-4k-player`，FFmpeg 子进程方案，仅作性能旁证，不是本设计的解码方案）。

## 0. 结论

1. **可行，且分工比 GPUI 版更简单**：libmpv 继续负责解码与出帧（软渲染到内存），CPUI 负责全部界面、位图合成与上屏。不引入 FFmpeg 子进程，也不改写 libmpv FFI。
2. **约 2160 行框架无关代码原样复用**：`layout.rs`(280) / `model.rs`(215) / `combination.rs`(138) / `storage.rs`(502) / `player.rs`(581) / `mpv_gl.rs`(443) 不改逻辑，连同 18 个单测一起搬。`video.rs`(114) 只把帧载体从 `gpui_kit::RenderImage` 换成 RGBA 字节块。需要重写的是 `app.rs`、`app/app_ui.rs`、`theme.rs`；`assets.rs` 与 `vendor/wgpu-hal` 补丁直接删除。
3. **性能旁证**：CPUI 四路实测（FFmpeg 预缩放到窗格尺寸 + CPUI 1:1 绘制，1920×1080 物理窗口、60Hz tick）四路 1080p 30fps 时丢帧 0、paint 4.4–5.3 ms/帧、最慢一路 29.57–29.66 fps、整棵树 CPU 均值 14.2%、峰值工作集 720 MB。说明 CPU 合成与上屏不是瓶颈；重写后真正的性能未知量是 libmpv 的软件渲染 worker 能不能在 33 ms 内完成四路 1080p→960×540（旧 GPUI 版记录约 28–29 fps，需在 M1 复测）。
4. **按键抬起由补充的 `keypoll.rs` 层解决，不改 CPUI**：CPUI 0.4.3 只把按键**按下**（含 OS 自动重复）送入应用，没有抬起事件，但不需要它提供——按下仍由 CPUI 事件给出，另用跨平台库 `device_query 4.0.1`（`DeviceState::get_keys()`）轮询 ←/→ 的物理按下状态，不自己写平台 API（用户决定）。在 `update()` 里以 60Hz 驱动 `HoldState`。旧版语义可逐条复刻：短按在抬起时跳 10s；按住 ≥500ms 每 500ms 跳一次、松开不补跳；同方向重复忽略；反向键/其它键/Esc/输入聚焦/通知取消按住（§5.5、§6.1）。限制：纯 Wayland（无 X11/XWayland 会话）无法查询全局键状态，退化为按下即跳；目标平台 Windows 与麒麟 X11 不受影响。其余功能可对等。

## 1. 范围与验收口径

### 1.1 功能对等（以旧版源码为准，不以旧 README 为准）

| 功能 | 旧版规则（实现口径） | 重写要求 |
|---|---|---|
| 窗口 | 初始 1280×800 逻辑像素居中、原生标题栏、标题 mvPlayer、app_id io.github.mvplayer、未设最小尺寸 | 对等；CPUI 用 `Options::new("mvPlayer").size(1280,800).centered().app_id(...).appearance(Dark)` |
| 四路 + 七布局 | 独占/左右双列/上下双列/左一右二/左二右一/左上三格/四宫格；`valid_for(count)` 才可切；装/卸后自动回默认布局；路数按槽位顺序前移 | 对等（`layout.rs` 复用） |
| 舞台与中缝 | 舞台 = 窗口 − 50 − 28 逻辑像素；GAP=5 逻辑像素；比例 0.1–0.9；竖带全高；横带全宽（ThreeL 只在右列、ThreeR 只在左列）；ThreeQ 右下空位；0 路时整舞台空位「空位 · 拖入视频」 | 对等（CPUI 用 overlay 色带 + 命中测试实现，§12 第 11 条） |
| 每路 HUD | 时间 `clock(pos) / clock(dur)`、进度条（拖动中不被 200ms tick 覆盖，松开才 seek）、档位下拉（settings.steps）、−、播放/暂停、＋、倍速下拉（settings.rates）、移除；顶部左标题 chip、右有效倍率 chip | 对等；控件换成 CPUI 对应件，§5.3 |
| 工具栏 | 左：打开视频、历史（含条数）、竖分隔、7 个布局按钮（无效禁用，tooltip 带名称与数字键）；中：全局 «、档位、»、全部暂停/播放；右：全局倍速、叠加 −/步长/＋/徽标、设置 | 对等；下拉由 `dropdown_menu` 改为 `ui.select`（§5.2） |
| 底栏 | 路径状态 + 「N 路播放中 · M 路已暂停」+ 基线/叠加后倍率列表；右侧固定提示文案 | 对等 |
| 键盘 | Esc 关通知/面板；设置输入聚焦时屏蔽空格/数字/左右（Esc 仍生效）；空格全部暂停/继续；1–7 切布局（无效静默）；←/→ ±10s（短按抬起跳一次；按住 500ms 起每 500ms 跳一次） | 对等（`keypoll.rs` 取得 ←/→ 的抬起/按住状态，§5.5） |
| 打开视频 | 应用内文件面板（非系统对话框）：起始 home 目录、隐藏 dot 文件、只显示视频扩展名（mkv/mp4/webm/mov/avi，大小写不敏感）、目录在前、按名称升序、整行点击进目录、文件行点击/复选框勾选、已选计数与合计大小、按路径排序打开、超过空槽逐个弹「已是 4 路」 | 对等（UI 用 CPUI 行容器 + 复选框，逻辑从 app.rs 抽到 `files.rs`） |
| 系统拖放 | 根窗口任意位置接收，按顺序进第一个空槽，不过滤扩展名 | 对等（`ui.dropped_files()`，第一 pass 处理） |
| 播放控制 | 单路播放/暂停（ended 时从头播）、±step、seek 到 fraction、全局 «/»、全部暂停/继续、全局倍速（固定 10 档）、单路倍速（settings.rates）、叠加倍率（步长 0.1/0.25/0.5/1.0，范围 −0.5..7.5，有效倍率 clamp(base+overlay,0.5,8.0)） | 对等（`model.rs` 复用） |
| 设置面板 | rates/steps（逗号/中文逗号/空格切分，空则回默认）、播放历史开关、历史组合等待 0–600 秒校验；恢复默认；取消不保存；保存后关闭 | 对等；顺带修正旧版两处不符文案（见 §1.3） |
| 播放历史 | 键 `path|size|mtime`；5 秒存盘 + 单路/全部暂停、移除、恢复组合、退出时保存；续播位置尾部 5 秒内不续；history=false 不写盘；面板「继续」/「清除历史」；按更新时间倒序；上限 200 | 对等（`storage.rs` 复用） |
| 历史组合 | 布局+有序文件在设置等待时间内不变则记住（最多 100，独立于 history 开关，wait=0 关闭）；恢复前先记住当前组合；文件缺失时禁止恢复并提示；按路径存在性标「缺失」 | 对等（`combination.rs`/`storage.rs` 复用） |
| 通知框 | 520 宽居中卡片 + scrim；标题/正文/确定；Esc/Enter/点 scrim 关闭；设置校验失败时叠在面板之上 | 对等（舞台范围 overlay，§5.4） |
| 退出与持久化 | 关闭窗口时停 worker、join、刷新实时状态、记录并保存历史、保存组合 | 对等：`App::update` 检测无窗口 → shutdown，`impl Drop` 兜底（§3.6） |
| 环境变量 | MVPLAYER_LIBMPV（库路径）、MVPLAYER_AO（输出设备）、MVPLAYER_OPEN（启动打开，「;」分隔）、MVPLAYER_PANEL（files/history/settings） | 全部保留；启动钩子在首个 `update()` 执行一次 |

说明：旧版 AppView 同时使用 `slot.status` 作为唯一渲染/状态数据源，UI 主动操作（seek/nudge/toggle）乐观更新 status，真实值随帧快照回来覆盖；本方案原样保留该模型。

### 1.2 性能验收（已批准口径）

与 `cpui-4k-player/bench/bench4pane.ps1` 同口径，便于和已有四路数据直接对比：

- 测试机：本机 Windows（i7-12650H / RTX 4060 Laptop / 2560×1440 150%）。窗口内容尺寸按**物理像素**给定为 1920×1080（CPUI `Options::size` 是逻辑像素，必须按 `scale_factor` 换算，见 §3.4）。
- 主用例：四路 1080p（`1080p-sample-10s/20s/30s/10s.mp4`，无 HUD 统计模式），每组 3 次 × 12 s。通过条件：`exit=0`、目标窗口尺寸误差 ≤1 px、所有路 `dropped=0`、最慢一路 `shown_fps ≥ 29.0`。
- 对照用例：四路 720p 窗口（960×540 物理内容区）与四路竖屏；四路 4K 源→960×540 窗格只记录不设门槛（旧 GPUI 版与 CPUI+FFmpeg 版四路 4K 都未稳 30）。
- 每组记录：各路 shown/produced/dropped、最慢路 fps、paint/layout/total 均值、间隔 p95/max、首帧、整树 CPU 均值/峰值、树峰值工作集、退出码。
- 验收数据必须来自完整界面（不是四路 demo）。若 worker 成为瓶颈，按 §6.4 的备选方案优化后重测，不以调低口径过关。
- 麒麟 VM 同样要求四路 1080p 窗口 30fps（已确认）：先记录实际数据，确实达不到再向用户汇报并讨论。

### 1.3 重写时顺带修正的旧版已知问题（已批准）

1. 设置面板副标题「改动立即生效」与实现（点保存才应用）不符 → 改为「点击保存后生效」；rates 说明「出现在全局倍速与每路倍速下拉里」与实现（全局固定预设）不符 → 改为「出现在每路倍速下拉里」。
2. `history=false` 时点「清除历史」只清内存不写盘，重启后旧记录回来 → 已确认：无视 history 开关落盘清空后的历史。
3. 旧版 README 记录的个别口径与代码不符——重写后以新 README 为准，逐条按源码核对。

### 1.4 非目标

- 不使用也不等待 CPUI 的「GPU 视频子图层」（0.4.3 无此 API；路线图上的计划项）。
- 不更换解码后端（不引入 ffmpeg.exe 子进程；FFmpeg 库由 libmpv 内部使用）。
- 不新增音频控制、字幕、音轨、播放列表、AB 循环；不改变 libmpv 选项集（`vo=libmpv`、`audio-pitch-correction=yes`、`hwdec=auto-safe`、`keep-open=yes`、可选 `ao`）。
- 不做与旧版的像素级视觉复刻（颜色、间距、控件尺寸按 CPUI 主题重新映射；布局/交互/文案对等）。
- 不修改、不删除 `F:/programing/mvplayer-gpui`。

## 2. 总体架构与分工

```
UI 线程（CPUI / winit 事件循环）
  App::ui()      仅窗口帧内：构建界面、应用输入（点击/文本/拖放/快捷键）
  App::update()  启动/每次 Waker/窗口关闭后/绘制前：取帧建 Bitmap、200ms 事务、退出收尾
       ▲ Waker::wake()（每 16.667ms）                 ▲ take_latest()
pacer 线程（60Hz）                             render worker 线程（16ms 周期）
  固定相位 sleep → wake                          逐路 player.render_bgr0(目标尺寸) → RGBA 转换
                                                → publish_latest(slot, epoch, status, 像素)
                                                → 每路最新帧邮箱（覆盖式，不排队）
                                                          │ 逐路 Mutex<MpvInner>
                                                libmpv ×4（软渲染到内存；Linux 旧版走 EGL/FBO）
```

关键决策与理由：

1. **继续用 libmpv，不换 FFmpeg 子进程**。libmpv 承担 seek/倍速/暂停/音频时钟/EOF；换成 ffmpeg.exe 等于重写整条播放引擎，且每次 seek 重启进程不可接受。分工与 GPUI 版相同：libmpv 只出像素帧，CPUI 负责画。
2. **60Hz 定时唤醒（pacer）+ 最新帧邮箱**，不是「有帧就唤醒」。CPUI 四路实测：发布即唤醒被合并到约 70 次/秒且偶发长停顿，四路各丢 6–7 帧；30Hz tick 与 30fps 源周期几乎相同导致边界竞态丢帧；60Hz tick 下每个 30fps 源帧都能落进独立 `update()`，四路 0 丢帧。所以沿用 fourpane 的 60Hz pacer 线程，只做 `waker.wake()`。
3. **Bitmap 只在 UI 线程（`update()`）创建**；worker 只交 `Arc<[u8]>`。CPUI 的 `Bitmap::from_rgba(w, h, arc)` 接收 `Into<Arc<[u8]>>`，直接移入不复制；UI 线程只做「取邮箱 → 建 Bitmap → 存 slot」。
4. **画面物理 1:1**：渲染目标 = 窗格内按 Contain 求出的**显示物理尺寸**；`ui.image(bitmap).size(w/scale, h/scale)`。CPUI 的 Image 按「逻辑尺寸 × scale」得到物理面积，目标小于位图才做面积平均（每个新 Bitmap 都重算），≥位图则直接画。位图物理尺寸 == 绘制物理面积时零缩放成本（与 fourpane 实测路径相同）。
5. **200ms 事务并入 `update()`**（按 `Instant` 节流），不再起 GPUI 异步任务或额外线程；60Hz pacer 保证检查频率。

## 3. 帧路径、尺寸与线程细节

### 3.1 线程清单（全部长驻线程）

| 线程 | 数量 | 职责 | 退出 |
|---|---|---|---|
| UI 线程（CPUI 事件循环） | 1 | `ui()` 绘制与输入处理；`update()` 取帧、tick、退出收尾；libmpv 控制调用 | 窗口全关 |
| `mvplayer-render` worker | 1（备选 4，见 §6.4） | 16ms 周期逐路软渲染、RGBA 转换、发布到邮箱 | `stop` 标志 + join |
| `mvplayer-pacer` | 1 | 60Hz 固定相位 `Waker::wake()` | `pacer_stop` 标志 |
| libmpv 内部线程 | 每路若干 | 解码/音频输出（mpv 自管） | player Drop 时 `mpv_terminate_destroy` |

不新增：tick 线程、长按线程、历史线程（全部改为 `update()` 内状态机）。键盘按住状态由 `update()` 每拍轮询 `keypoll.rs` 得到，不另开线程。

### 3.2 worker 与像素格式（对旧 `video.rs` 的修改）

- `Frame`：`{ width: u32, height: u32, data: Arc<[u8]> }`，行优先 RGBA8、非预乘、alpha=255。
- SW 路径：`render_bgr0` 返回 bgr0 字节（B,G,R,X），worker 原地改为 RGBA：遍历 4 字节块 `swap(0,2)` 并 `p[3]=255`（旧代码只写 alpha）。
- Linux GL 回退路径：`glReadPixels(GL_RGBA)` 本来就是 RGBA8；删除 `player.rs` 中把所有像素 `swap(0,2)` 改成 BGRA 的循环，只保留 `alpha=255`（省一次全图遍历）。`FLIP_Y=0` 与其余 GL 细节保持不变。
- worker 每个 job：`player.render_bgr0(target_w, target_h)` → 转换 → `publish_latest(slot, LatestFrame { epoch, frame, status })`。失败（返回 None）跳过本路，保留旧帧。
- `LatestFrame` 邮箱、`epoch` 校验、`set_target` 原子量、`jobs` 重建（`publish_jobs`）全部沿用旧逻辑；`RenderState` 除帧类型外不改。
- 帧周期保持 16ms；单帧四路超时的分析见 §6.4。

### 3.3 UI 取帧（`App::update`）

```rust
fn update(&mut self, app: &mut AppControl<'_>) {
    if app.windows().is_empty() { self.shutdown(); app.quit(); return; }
    if !self.started { self.start(app); }              // 保存 waker、起 pacer、处理启动环境变量
    for slot in &mut self.slots {
        if let Some(latest) = self.shared.take_latest(slot_idx) {
            if slot.is_loaded() && slot.epoch == latest.epoch {
                if let Some(bmp) = Bitmap::from_rgba(latest.frame.width, latest.frame.height, latest.frame.data) {
                    slot.frame = Some(bmp);
                }
                slot.status = latest.status;
            }
        }
    }
    let now = Instant::now();
    if now.duration_since(self.last_tick) >= Duration::from_millis(200) { self.on_tick(now); }
    if now.duration_since(self.last_hist_save) >= HISTORY_SAVE_INTERVAL { self.persist_history_now(now); }
    self.poll_combination_watch(now);
}
```

- `update()` 在启动、每次 `waker.wake()`、窗口关闭后、任何窗口绘制前被 CPUI 调用（0.4.3：`app/runner.rs:687–727`）；`Ui::waker().wake()` 触发 `update()` 后整窗重绘，所以 60Hz 下每拍都有一次重绘。
- 窗口最小化时 CPUI 不跑 `ui()`（`view.rs:585–597`），但 pacer 仍在唤醒 `update()`；可在 `update()` 里用 `app.is_window_minimized(Window::MAIN)` 跳过取帧与 Bitmap 构建，恢复后自动取最新帧（可选优化）。
- 所有 `AppState` 字段只在 UI 线程读写；worker 只碰 `RenderState`（邮箱、jobs、目标尺寸、stop）。跨线程共享仅 `Arc<RenderState>`、`Waker`、`Arc<AtomicBool>`。

### 3.4 渲染目标、Contain 与 DPI

- CPUI 的坐标都是**逻辑像素**；`Options::size`、`Ui::window_size()`、`Place::At`、控件尺寸均为逻辑像素；`Ui::scale_factor()` 给系统缩放。物理像素 = 逻辑 × scale。
- `stage=(window.frame_w, window.frame_h − 50 − 28)`（逻辑）；本机 150% 时初始 1280×800 逻辑 → 1920×1200 物理，舞台 1920×1083 物理。
- 每格逻辑矩形 `rect = layout::compute(layout, stage_w, stage_h, ratios, GAP)`（沿用 layout.rs）。窗格物理区域：`(rect.x*scale, rect.y*scale, rect.w*scale, rect.h*scale)`（取整）。
- 视频显示尺寸取 `status.video_width/video_height`（mpv `dwidth/dheight`，已含旋转与 PAR；为 0 时用窗格物理尺寸兜底）。
- Contain 内框（物理像素）：`fit = min(pw/vw, ph/vh)`；`dw = even_round(vw*fit)`、`dh = even_round(vh*fit)`，最小 32；写入 `RenderState::set_target(slot, dw, dh)`。`set_target` 的上限从旧版 1920×1080 提到 3840×2160（4K 显示器单路；内存见 §6.6）。
- 绘制：逻辑内框左上 `x = rect.x + (rect.w − dw/scale)/2`、`y = rect.y + (rect.h − dh/scale)/2`；`ui.image(bitmap).size(dw as f32/scale, dh as f32/scale)`。CPUI 内 `drawn_size = round(rect*scale) = (dw,dh)`，与位图尺寸一致 → 不做任何重采样（Bitmap 的 `key` 每帧不同也不会触发缩放缓存重建）。
- 窗口放大/缩小、拖分隔带、换布局时：`ui()` 每帧开头重算目标尺寸并写原子量；worker 下一轮（≤16ms）按新尺寸出帧。过渡帧中新 Bitmap 尺寸与内框不一致，CPUI 缩放到物理内框一次（每个新帧一次），直到新目标帧到达；与旧版行为一致（旧帧拉伸直到新帧）。
- 首帧/未知视频尺寸：按窗格物理尺寸出帧（此时 Contain = 全窗格）。mpv 打开后 `dwidth/dheight` 即可读，通常不等首帧。
- Linux 旧版 `fit_video_target` 的「不放大」规则取消，统一为按显示尺寸渲染（含放大交给 mpv 的缩放器），避免 CPUI 端的额外成本；`dwidth/dheight` 读取逻辑保留。
- 空窗格：无帧时画窗格底色 PANE；0 路时画整舞台空位。

### 3.5 刷新节奏与丢帧语义

- pacer 周期 16.667ms：固定相位 sleep 到 next，然后 `waker.wake()`；同拍不补发；落后太多时重置相位。启动时先经 `update()` 保存 `ui.waker()` 再起线程。
- 邮箱每路最多一帧，覆盖不排队：`dropped` 的定义沿用旧版——发布时邮箱里已有未消费帧才计丢；生产者本身低于 30fps 时 `dropped=0` 但 `shown_fps` 低，不能只看丢帧。
- 交互输入（点击、按键、文本、拖放）由 CPUI 事件循环触发重绘；不影响 pacer。空闲（无视频、无事件）时 pacer 仍会以 60Hz 唤醒重绘；若未来要省电，可在 `update()` 无变化时不唤醒；0.4.3 的 Waker 无法只更新不重绘，首版不做。

### 3.6 启动与关闭

```rust
fn run() -> Result<(), cpui::Error> {
    let options = Options::new("mvPlayer").size(1280, 800).centered()
        .app_id("io.github.mvplayer").appearance(Appearance::Dark).theme(theme::theme());
    cpui::run(options, AppState::new())
}

impl App for AppState {
    fn update(&mut self, app: &mut AppControl<'_>) { /* 无窗口 → shutdown + quit */ }
    fn ui(&mut self, ui: &mut Ui<'_>) { /* 绘制 + 输入 */ }
}

impl Drop for AppState { fn drop(&mut self) { self.shutdown(); } }
```

`shutdown()`（幂等）：`pacer_stop=true` → `shared.stop()` → `worker.join()` → `refresh_all_status_live()`（对每路持锁读 `playback_status`）→ `record_history_now()` → `save_history_now()` → `poll_combination_watch()`；与旧版 `AppView::drop` 顺序一致。

## 4. 工程结构、模块与状态

### 4.1 目录（新 crate `mvplayer-cpui`）

```
F:/programing/mvplayer-cpui/
  Cargo.toml
  src/
    main.rs          入口；Windows GUI 子系统；日志初始化（保留 Linux stderr logger）
    lib.rs           模块声明；#[cfg(target_os="linux")] mod mpv_gl
    layout.rs        原样复制（7 布局、compute、drag、empty_cell；5 单测）
    model.rs         原样复制（倍速/叠加、parse、clock、short_name、human_size、rate_list；4 单测）
    combination.rs   原样复制（CombinationWatch 状态机；5 单测）
    storage.rs       原样复制（settings/history/combinations JSON；4 单测）
    player.rs        原样复制，仅 GL 回退像素输出改 RGBA（§3.2）
    mpv_gl.rs        原样复制（Linux）
    video.rs         RenderState/邮箱/目标尺寸/worker；帧类型改 RGBA；新增统计计数
    files.rs         【新】FilesPanelState 的纯逻辑：home、list_dir、navigate/up、选择集、合计大小
    theme.rs         【重写】CPUI Theme 配色/字号/圆角映射
    app.rs           AppState 字段与全部非 UI 逻辑（从旧 AppView 迁移，去掉 GPUI 类型）
    app/
      ui.rs          impl App for AppState::ui：整体顺序（工具栏、舞台、窗格、分隔带、面板、通知）与全局键
      toolbar.rs     工具栏
      stage.rs       舞台/空位/窗格/HUD/分隔带拖动
      panels.rs      文件/历史/设置三个面板与通知框
  bench/            【后续】性能脚本与结果（对齐 cpui-4k-player/bench 的做法）
  README.md         【后续】
```

`Cargo.toml` 依赖：`cpui = "=0.4.3"`（固定版本；cpui 默认 features 为空，不需要 png/jpeg/webp/i18n）、`serde`+`serde_json`、`libloading 0.8`、`chrono 0.4`（clock）、`log`（如保留 Linux logger）。删除：`gpui-kit`、`gpui-component`、`rust-embed`、`image`、`smallvec`、`[patch.crates-io] wgpu-hal` 与 `vendor/`。profile（release lto/codegen-units/panic/strip、dev debug=0）沿用旧工程，dist 配置去掉不再需要的 crates。

### 4.2 旧模块处置一览

| 旧文件 | 行数 | 处置 | 说明 |
|---|---:|---|---|
| layout.rs | 280 | 原样 | 含 5 单测 |
| model.rs | 215 | 原样 | 含 4 单测 |
| combination.rs | 138 | 原样 | 含 5 单测 |
| storage.rs | 502 | 原样 | 含 4 单测；测试写 `.dsh-tmp` 在项目内 |
| player.rs | 581 | 小改 | GL 回退输出 RGBA；其余 FFI、选项、状态读取不动 |
| mpv_gl.rs | 443 | 原样（仅注释） | 删除「恢复 ES API 给 wgpu 用」的过时注释；调用保留 |
| video.rs | 114 | 改类型 | RenderImage → RGBA `Arc<[u8]>`；worker/邮箱/epoch/尺寸不变 |
| app.rs | 838 | 重写（迁移逻辑） | 逻辑函数按原语义迁移；GPUI entity/任务/订阅/焦点改为普通字段与 `update()` 轮询 |
| app/app_ui.rs | 727 | 重写 | 用 CPUI 控件与 overlay 重新实现 |
| theme.rs | 108 | 重写 | CPUI Theme 字段映射 |
| assets.rs | 39 | 删除 | CPUI 图标内建（`IconName`），布局图标用近似替代或 canvas 自绘 |
| main.rs / lib.rs | 31 / 13 | 微调 | 入口换 `cpui::run`；模块声明同步 |

### 4.3 AppState 字段（对应旧 AppView，去掉 GPUI 类型）

- 路径与存储：`history_path`、`settings_path`、`combinations_path`、`settings: Settings`、`history: HistoryStore`、`combinations: CombinationStore`、`combo_watch: CombinationWatch`、`history_tab: HistoryTab`、`combo_missing_paths: BTreeSet<String>`。
- 播放：`mpv_api: Option<Arc<MpvLibrary>>`、`slots: [Slot; 4]`、`next_epoch: u64 = 10`。`Slot { path, player: Option<Arc<MpvPlayer>>, base_rate=1.0, step_seconds=10, pending_seek: Option<i64>, epoch, frame: Option<Bitmap>, status: PlaybackStatus }`。
- 布局与倍率：`layout = One`、`ratios = Ratios::default()`、`overlay = 0.0`、`overlay_step = 0.25`、`global_step = 10`、`global_speed_label = "1.0×"`。
- 界面状态：`panel: Option<Panel>`、`notice: Option<Notice>`、`files: FilesPanelState`、`settings_history_draft: bool`、`settings_drafts: SettingsDrafts { rates: String, steps: String, wait: String }`、`sliders: [f32; 4]`（0..=1 比例）、`slider_dragging: [bool; 4]`。
 - 交互状态：`last_hist_save: Instant`、`split_drag: Option<SplitDrag>`、`hold: HoldState { dir: Option<i64>, next_step: Instant, ticks: u32 }`（对应旧版 `hold_dir`/`hold_ticks`，§5.5）、`inputs_focused: bool`（上一帧 `ui()` 记录的文本输入聚焦快照，`update()` 的按住状态机读取）、`keypoll: KeyPoll`、`last_tick: Instant`、`focus_sink: Option<Id>`（根焦点哨兵，§5.5）、`startup_done: bool`。
- 后台：`waker: Option<Waker>`、`shared: Arc<RenderState>`、`worker: Option<JoinHandle<()>>`、`pacer: Option<JoinHandle<()>>`、`pacer_stop: Arc<AtomicBool>`、`started: bool`。
- 统计（可选，环境变量 `MVPLAYER_STATS=<path>` 开启）：每路 produced/shown/dropped、首帧时刻、Bitmap 构建耗时、FrameTiming 样本、退出写 JSON。默认零开销（环境变量未设不采集）。

### 4.4 状态迁移原则（即时模式下的副作用边界）

1. **会改变状态且依赖用户输入的点击/文本/拖放/快捷键，在 `ui()` 内就地把状态改掉**（即时模式惯例）；这些交互结果在 CPUI 中一次事件只生效一次（`clicked()` 等交互结果只在下一 pass 为真，随后 pass 不再为真）。所有处理函数按当前状态幂等：`set_layout(same)` 无副作用、`close_panel` 已关则 no-op。
2. **和输入无关、按时间推进的事务一律放 `update()`**：取帧、200ms tick（pending seek、滑块跟随）、5s 历史保存、组合等待、退出收尾。`ui()` 里绝不写「每帧计数/累加/时间推进」。
3. **重复按键去重（关键）**：CPUI 0.4.3 一帧可跑多 pass，每个后续 pass 前都会调用 `input.end_frame()`（`context.rs:1251`），清掉 `pressed/released/keys/shortcuts/dropped` 等（`input.rs:1026–1053`），所以普通按键**不会**在后续 pass 重复出现。例外是 `hold_later()`/`release_held()`（`input.rs:916–943, 1009–1023`）：同一帧内排在别的按键文本之后的键（例如 `a` 后紧跟空格）会先被扣住、在后续 pass 重新放回 `keys`；这类键的 `key_pressed` 在后续 pass 仍可能为真（`ui.rs:2086`）。因此：
   - `Space`、`Escape`、`Enter`、`Left`、`Right` 先用 `ui.key_pressed(Key::X)` 确认未被控件/弹出菜单认领，为真后再 `ui.take_key(Key::X)` 消费（从 `input.keys` 和 `shortcuts` 中移除，后续 pass 不再看见）。无条件 `take_key` 会把聚焦控件或打开的下拉菜单要用的键也抢走，禁止；
   - `Left`/`Right` 在 `!inputs_focused` 且 `key_pressed` 为真时 `take_key` 后只调用 `self.start_hold(dir)`（不立即 seek）；OS 自动重复的 Pressed 因 `hold.dir` 已是同方向而被忽略（§5.5）；
   - `1`–`7` 是字符 Shortcut（如数字 1 字符），无对应消费 API；处理动作 `set_layout` 天然幂等（同一布局重复设置无变化），可安全重入；
   - 不允许在 `ui()` 里对 `key_pressed`/`shortcut_pressed` 做非幂等动作（如 toggle）。所有 toggle 类（空格暂停）必须走 `take_key`。
   - 文本输入框聚焦时：用其 `Response::focused()` 结果（声明文本控件后取得）门控全局键；CPUI 本身也会让聚焦控件消费编辑键。Escape 先用 `take_key` 在输入框之后调用（GPUI 语义：输入聚焦时 Esc 仍关面板）。
4. **焦点**：CPUI 没有「归还根焦点」的显式 API。设一个 1×1 透明、`focusable()` 的根哨兵 Canvas（`ui.canvas(1,1).focusable()`），保存其 Response/Id；凡旧版调用 `window.focus(root)` 的 9 处（初始、恢复组合、关面板、文件面板导航/上级/勾选/打开、保存设置、打开历史条目、关通知）改为 `ui.focus(&sink)`。这样按钮点击后空格不会被该按钮吞掉，滑块拖动后左右键不被滑块吞掉。哨兵在每帧最早声明，保证本帧后续 `focus()` 能找到它。

## 5. 界面实现映射（逐区域）

### 5.1 根与舞台的坐标

- 根：`ui.column().fill().bg(BG)`，子项依次：工具栏（`h(50)` 固定高）、舞台（`w_fill().h_fill()` 占满剩余）、底栏（`h(28)`）。
- 舞台内所有内容用**窗口坐标 overlay** 绘制（`ui.overlay(Place::At(x, y))`，`At` 为窗口逻辑像素左上）：窗格的 y 坐标都要加 `TOOLBAR_HEIGHT=50`。建议封装 `fn stage_to_window(rect) -> (x,y)`，避免旧版 `event.position.y − TOOLBAR_HEIGHT` 的坐标混用。
- 舞台矩形 `stage_w = window_w, stage_h = max(window_h − 50 − 28, 1)`，每帧从 `ui.window_size()` 重算（与旧版 `stage_geometry` 同）。
- overlay 不自动被窗口裁剪；窗口过小时面板卡片可能越过舞台/窗口。为保持旧版「面板只盖舞台、舞台裁剪」，建议 `Options::min_size(720, 480)`（旧版无最小尺寸；作为改进需确认；若不设，则卡片尺寸按 `min(设计尺寸, stage−32)` 收缩）。

### 5.2 工具栏（高 50，px 12，bg CHROME，下边线 1px LINE）

`ui.row().w_fill().h(50).px(12).items_center().justify_between()`，三组 `ui.row().gap(6)`：

- 左组：`ui.button("打开视频").primary().small().icon(IconName::Plus)`；`ui.button(历史标签).small().icon(IconName::History)`（历史标签 `历史 {n}` 或 `历史`）；竖分隔 `h(24) w(1) bg LINE`；7 个布局按钮：`ui.button(布局名).icon(近似图标).ghost().small().icon_only().tooltip("{名称}（{数字}）")`，无效时 `.disabled(true)` + tooltip「{名称}：需要 N 路视频」，当前布局用 `.outline()` 或 `.primary()` 表示选中（CPUI Button 无 `selected` 态）。
- 中组：`全局`(11px muted) → `«` ghost small → 档位 `ui.select(&mut self.global_step, &[(10,"10s"),(30,"30s"),(60,"60s"),(120,"120s")]).small()` → `»` → 全部暂停/播放 `ui.button(文案).small().icon(Play/Pause)`。
- 右组：`全局倍速`(11 muted) → `ui.select(&mut self.global_speed, &preset_rate_options).small()`（值可用索引或标签 String，见 §5.6）→ `叠加`(11 muted) → `−` ghost small → 步长 select（"0.1"/"0.25"/"0.5"/"1.0"）→ `+` ghost small → 徽标 `ui.badge(model::overlay_label(overlay)).primary()`（或手工容器：accent_weak 底、accent 字、圆角 3、px6 py2、11px）→ 设置图标按钮 ghost small tooltip「设置」。
- 布局图标替代（cpui-icons 0.4.3 没有 Square/Columns2/Rows2/PanelsLeftBottom/PanelsRightBottom/PanelsTopLeft/Grid2x2）：One→`WindowMaximize`、TwoV→`Compare`、TwoH→`SingleColumn`、ThreeL→`PanelRight`、ThreeR→`Sidebar`、ThreeQ→`SplitView`、Four→`Modules`；按钮文本（无障碍名）与 tooltip 写清名称与数字键。需与旧版字形一致时再用 canvas 自绘（§6.9）。
- 窗口宽度不足时三组可能溢出；`min_size(720, 480)` 是检查项之一（M2 手动测试矩阵包含 720 宽）。

### 5.3 舞台、窗格与分隔带

1. 先铺满舞台底：`ui.overlay(Place::At(0, 50))` 内 `ui.column().size(stage_w, stage_h).bg(BG)`。
2. `visible_slots()` 与 `rects = layout::compute(...)`（`GAP=5.0`）一一配对；0 路 → 整舞台空位卡片（bg PANE、`rounded(4)`、`border(1, EMPTY_BORDER)`、居中 12px muted「空位 · 拖入视频」）；ThreeQ 右下空位同款。
3. 每个窗格（叠加顺序严格按旧版）：
   - **窗格底**：`ui.overlay(Place::At(rect.x, rect.y + 50))` → `ui.column().size(rect.w, rect.h).bg(PANE).overflow_hidden()`。
   - **视频帧**：`ui.overlay(Place::At(frame_x, frame_y + 50))` → `ui.image(bitmap).size(dw as f32/scale, dh as f32/scale).alt(...)`；位置由 §3.4 的 Contain 内框算得，居中于窗格。
   - **顶部 overlay 行**（`Place::At(rect.x+8, rect.y+58)`，宽 `rect.w−16`）：左标题 chip（`short_name`，12px，chip_bg 0.55，圆角 3，px7 py2，`max_w(rect.w−150)` + `.truncate()`），右有效倍率 chip（`{:.2}×`，11px，accent_weak 底、accent 字，圆角 3，px6 py2）。
   - **底部 HUD**（`Place::At(rect.x, rect.y + rect.h − 42)`）：`ui.row().w(rect.w).h(42).bg(HUD_BG 0.62).px(6).gap(5).items_center()`：
     - 时间 `ui.text(format!("{} / {}", clock(pos), clock(dur))).text_size(11).text_color(TEXT).tabular_nums(true)`（CPUI 新能力；可加 `.truncate()` 防窄窗格溢出）；
     - 进度条：`let resp = ui.slider(&mut self.sliders[i], 0.0..=1.0)`（不设 step 时浮点默认范围 1%），`w_fill`，可包一层 `.min_w(24)`；交互规则见下；
     - 档位 select（`small`，选项来自 `settings.steps` 原字符串；绑定值用索引，§5.6）；
     - − / 播放暂停 / ＋：`ui.button("后退一个档位").icon(IconName::Minus).ghost().small().icon_only().tooltip("后退一个档位")`、中间 `icon(Play/Pause)` tooltip「播放/暂停」、右边 `Plus` tooltip「前进一个档位」；
     - 倍速 select（`small`，选项来自 `settings.rates`；label 显示 `{:.2}×` 基线倍率）；
     - 移除：`icon(IconName::Close)` ghost small tooltip「移除这一路」。
   - **进度条交互**（替代 GPUI SliderState + 订阅）：每帧 `let resp = ui.slider(&mut self.sliders[i], 0.0..=1.0); let changed = resp.changed();`。`changed()` 仅表示本帧因用户交互而改变绑定值。拖动期间 `resp.pressed()` 为真、松开帧 `resp.released()` 为真（无独立 Releasing 事件）。规则：`changed` 且 `ui.input().down` → `slider_dragging[i]=true`（不 seek）；`changed` 且 `!down`（键盘方向键改值）→ 立即 `seek_pane_fraction(i, value)`；`slider_dragging[i] && (!ui.input().down || resp.released())` → 清 dragging 并 `seek_pane_fraction`。`update()` 的 200ms tick 在 `!slider_dragging[i]` 时把 `self.sliders[i]` 同步为 `position/duration`（差 >0.0002 才写，与旧版一致）。
   - **键的归属**：进度条、select、按钮会声明并消费按键；全局键处理放在所有窗格控件声明之后（§5.5）。
4. **分隔带**（在窗格之后声明）：`has_vertical = TwoV|ThreeL|ThreeR|ThreeQ|Four`：`x=(stage_w−GAP)*ratios.x, y=50, w=GAP, h=stage_h`；`has_horizontal = TwoH|ThreeQ`：`x=0, y=(stage_h−GAP)*ratios.y+50, w=stage_w, h=GAP`。实现：`ui.overlay(Place::At(x,y)).children(|ui| { let r = ui.canvas(w,h).paint(|p| p.rect(full, LINE)); if r.hovered() || dragging { ui.set_cursor(CursorIcon::ResizeColumn/ResizeRow); } r })`。
   - 按下（`r.pressed()`）：按旧版公式记录 `offset_x=(stage_w−GAP)*ratios.x − pointer_x`、`offset_y`（y 先减 50）与 kind；拖动帧：若 `split_drag` 有值且 `ui.input().down` 且 `ui.pointer()` 有值 → `ratios = layout::drag(layout, stage_w, stage_h, ratios, kind, x, y)`；`!down` 或指针丢失 → 清 `split_drag`。不需要鼠标捕获：指针按窗口坐标给，离开窗口时 `pointer()` 为 None。
   - 5 逻辑像素的命中带就是 Canvas 本身（与旧版一致）；竖带先声明、横带后声明（ThreeQ 交叉处横带在上，同旧版）。

### 5.4 面板与通知（CPUI 原生 dialog；下文旧自绘卡片方案已废弃，仅作内容组织参考）

**决策（2026-12-26 用户 m01269）**：界面能原生尽量原生，三个面板与通知一律用 CPUI 原生 `ui.dialog(key)`。

- 原生 dialog 固定宽 512（`DIALOG_WIDTH`，`theme.wider()`），高度随内容并被窗口高度约束；面板内容用 `ui.scroll()` 滚动列表，宽度按 512 重新排版。
- 原生 dialog 是整窗模态并带焦点陷阱：打开面板或通知期间不处理全局快捷键（空格/1–7/←→），由对话框控件与 Esc/scrim/关闭按钮负责；这是相对旧 GPUI 版的已知行为差异（旧版面板打开时空格仍可切换全部暂停）。
- 通知：`ui.dialog("notice").title(title)`，正文 `ui.text(message)`，底部右对齐单个「确定」primary 按钮 → `ui.close_dialog("notice")`；Esc/scrim 关闭由框架完成，应用用 `ui.dialog_dismissed("notice")` 清理 `notice` 状态。

旧的自绘 scrim + 卡片方案不再采用（下文尺寸与布局仅作内容组织参考）。

- 叠放顺序：窗格 → 分隔带 → 面板 → 通知（通知在最上）。
- 外框：`ui.overlay(Place::At(0, 50))` 内先铺 scrim（`ui.canvas(stage_w, stage_h).paint(|p| p.rect(全区域, SCRIM))` 得到 `r_scrim`），再 `ui.overlay(Place::At(card_x, 50+card_y))` 放卡片。卡片：bg PANE、`border(1, LINE)`、`rounded(4)`；宽高按旧版（文件 760×480、历史 720×480、设置 560×380；窗口小于设计尺寸时按 `min(设计, stage−32)` 收缩）；头 44px（标题 13px semibold、subtitle 11px muted、右上 X `IconName::Close` ghost small）、脚 44px、体占其余。
- scrim 关闭：`r_scrim.clicked()` 且 `ui.pointer()` 不在卡片矩形内（`card_rect = (card_x, 50+card_y, w, h)`）→ 关闭；卡片内部背景的点击不触发关闭。卡片内按钮/输入消费自己的点击。CPUI 的 `children_with_response` 可给容器带 hovered/pressed/clicked（容器内控件点击归控件，文本/图片等归容器），用于整行点击（§5.4.1）。
- 通知：`ui.overlay(Place::At(stage_x, 50))` scrim + 居中卡片（宽 520，高随内容）：头 42（标题 13px）、体 px16 py14（12px 正文，长路径按宽度折行）、脚 44 右对齐「确定」primary small。点击卡片外 scrim、确定、Esc、Enter 均关闭（`take_key`）。通知存在时其它全局键无效（在全局键处理最前面拦截，避免通知关闭后触发空格等）。

#### 5.4.1 文件面板（打开视频）

- 打开时 `files = FilesPanelState::new_home()`（Windows `%USERPROFILE%`；无则 HOME；无则 "."）。
- 体：路径行（h 34）：面包屑文本（分隔符统一 `/`，以 ` › ` 连接，不可点击）+ `↑ 上一级` small ghost 按钮；列头（h 26）：名称 / 大小 / 修改时间；滚动列表 `ui.scroll().h_fill().children(|ui| { 每行 })`（GPUI 也是一次性构建全部行，无需虚拟列表）；提示行（h 24）。
- 行高 32：目录行「▸ 名称」+ 大小(78) `—` + 修改时间(92)：整行用 `ui.row().w_fill().h(32).children_with_response(|ui| { ... }).1.clicked()` → 导航并 `return_focus()`。文件行：`ui.checkbox(&mut checked, "")` + 名称（short_name）+ 大小 + 修改时间；行点击或 checkbox `.changed()` → 切换 `BTreeSet<PathBuf>` 选中集（CPUI 规则里控件内点击归控件，应不会双触发；实现后验证）；选中行背景 accent_weak。
- 脚：左「已选 n 个 · 合计 X」；右「取消」ghost +「打开选中 (n)」primary（n=0 禁用）。点击打开：关面板、`return_focus()`、按 BTreeSet 路径顺序逐个 `add_file`（超过空槽由 add_file 逐个弹「已是 4 路」通知）。
- 目录读取/过滤/排序/大小/时间文案逻辑从旧 `app.rs:119–174` 原样移入 `files.rs` 并补单测（隐藏文件跳过、扩展名过滤、目录优先、大小写不敏感、空大小 `—`、metadata 失败降级）。

#### 5.4.2 历史面板

- `ui.tabs(&mut self.history_tab, &[(HistoryTab::Plays, "播放历史"), (HistoryTab::Combinations, "历史组合")])`。
- 播放历史页：subtitle「共 {len} 条」；滚动列表行高 56、底部线：第一行 `short_name(path)`，第二行 `history_subtitle`；当前已打开路径（按 path 字符串集合）高亮 accent_weak；整行点击或右侧「继续」ghost small → `history_open_path`（关面板 + add_file 到第一个空槽）；空态「还没有播放记录」；脚「清除历史」+「关闭」。
- 历史组合页：subtitle「共 {n} 条历史组合」；行：第一行「布局名 · N 路 · 记住于 相对时间」，其下每个文件一行「{slot+1}  {short_name}」缺失者追加「（缺失）」accent 色；整行或「恢复」ghost small → `restore_combination`（先 poll 当前组合，校验 layout/files 匹配与全部 is_file，否则通知；成功则逐个 remove_pane 再按序 add_file、设置 layout、关面板、刷新 flags）；空态按 wait==0 / 无记录区分文案；脚「清除历史组合」+「关闭」。
- 状态机/存储/文案函数全部复用 `storage.rs`/`combination.rs`/`model.rs`；仅渲染层重写。

#### 5.4.3 设置面板

- 打开时：`settings_history_draft = settings.history`；`settings_drafts.rates = join_list(&settings.rates)`、`steps` 同理、`wait = settings.combination_wait_secs.to_string()`（替代旧版 3 个 InputState::set_value）。
- 体四行：
  1. 「倍速列表」+ `ui.text_input(&mut drafts.rates)`（small, w_fill）+ 说明「逗号分隔；出现在每路倍速下拉里」；
  2. 「跳转档位」+ `ui.text_input(&mut drafts.steps)` + 「逗号分隔；每路 HUD 的档位下拉与 ± 用它」；
  3. 「播放历史」+ `ui.switch(&mut settings_history_draft, "记录每个文件的播放位置，重开时从上次位置继续")`；
  4. 「历史组合等待」+ `ui.text_input(&mut drafts.wait)`（宽 110）+「秒」+ 说明「布局与已打开视频保持不变达到该时间后，自动记住当前组合；0 关闭，范围 0–600」。
- 脚：左「恢复默认」（三个草稿写回默认：default_rates/default_steps/10、draft=true；不改 settings，不保存）；右「取消」+「保存」primary。
- 保存：`wait.trim().parse::<u32>()` 失败或 >600 → 通知「等待时间无效」/「历史组合等待需为 0–600 的整数秒。」（面板保持打开、通知叠在面板上）；否则 `split_list` 切分 rates/steps → `Settings{..}.normalized()` → `save()`（错误忽略，同旧版）→ 替换 settings → 关面板 → `return_focus()`。
- 聚焦守卫：每帧记录三个 text_input 的 `Response::focused()` 之或为 `inputs_focused`；全局键（空格/数字/左右）仅在 `!inputs_focused` 时处理；Esc 始终可关面板。

### 5.5 全局键处理（`ui()` 末尾、所有控件声明之后）

```rust
fn global_keys(&mut self, ui: &mut Ui<'_>, inputs_focused: bool) {
    self.inputs_focused = inputs_focused;                 // 供 update() 的按住状态机读取
    // 1) 通知：吞掉所有全局键，只认 Esc/Enter
    if self.notice.is_some() {
        let esc = ui.key_pressed(Key::Escape) && ui.take_key(Key::Escape);
        let enter = ui.key_pressed(Key::Enter) && ui.take_key(Key::Enter);
        let dismiss = esc || enter;
        if dismiss { self.dismiss_notice(ui); }
        return;
    }
    // 2) Esc：先停按住，再关面板（输入聚焦时也生效）
    if ui.key_pressed(Key::Escape) && ui.take_key(Key::Escape) {
        self.stop_hold();
        if self.panel.is_some() { self.close_panel(ui); }
        return;
    }
    if inputs_focused { return; }
    // 3) 左右：按下只 arm；松开/长按在 update() 的 poll_hold() 里判定（§5.5 下文）
    for (key, dir) in [(Key::Left, -1), (Key::Right, 1)] {
        if ui.key_pressed(key) && ui.take_key(key) { self.start_hold(dir); }
    }
    // 4) 空格：toggle_all（必须 take_key，禁止 key_pressed 直接 toggle）
    if ui.key_pressed(Key::Space) && ui.take_key(Key::Space) { self.stop_hold(); self.toggle_all(); }
    // 5) 1..7：set_layout（幂等，可安全重入）
    for (ch, layout) in layout_shortcuts() {
        if ui.shortcut_pressed(Shortcut::new(ch)) { self.stop_hold(); self.set_layout(layout); }
    }
}
```

 - 按下沿仍来自 CPUI 的 Pressed 事件，因此天然只在窗口获得键盘焦点时触发；但 CPUI 没有重复标志，要靠 `start_hold` 的「同方向已在按住则忽略」过滤 OS 自动重复，不能依赖它驱动长按。
 - `start_hold(dir)`：若 `hold.dir == Some(dir)` 直接返回；否则写入 `HoldState { dir: Some(dir), next_step: now + 500ms, ticks: 0 }`（等价旧版 `stop_hold()` + `start_hold(dir)`；`hold_generation` 的取消语义由每拍检查 `hold.dir` 覆盖）。`stop_hold()`：`hold.dir = None`。
 - **抬起与长按状态机（`update()` 每拍，60Hz）**：

```rust
fn poll_hold(&mut self, now: Instant) {
    let Some(dir) = self.hold.dir else { return };
    if self.keypoll.is_down(dir) == Some(false) {          // 物理键已松开（旧版 KeyUp 分支）
        let ticks = self.hold.ticks;
        self.hold.dir = None;
        if ticks == 0 && !self.inputs_focused && self.notice.is_none() {
            self.seek_all(dir * HOLD_STEP_MS);             // 短按：抬起时才跳一次
        }
        return;
    }
    if self.inputs_focused || self.notice.is_some() { self.hold.dir = None; return; } // 旧版在计时回调里停止
    if now >= self.hold.next_step {
        self.hold.ticks += 1;
        self.seek_all(dir * HOLD_STEP_MS);                 // 按住：+500ms 首次，之后每 500ms
        self.hold.next_step = now + HOLD_DELAY;            // 不平滑补拍，避免卡顿后连跳
    }
}
```

 - 行为逐条对照旧版 `app/app_ui.rs:645–723`：短按在抬起时跳一次（期间输入聚焦或出现通知则不跳）；按住在 +500ms 首次跳、之后每 500ms 跳一次、松开不补跳；同方向重复 Pressed 忽略；按住中按反向键 → 改按新方向（旧方向抬起被忽略）；按住中按其它键（空格/数字/Esc）取消；通知或文本输入聚焦终止按住。`seek_all` 只在 `update()`（或 `ui()` 里显式调用 `stop_hold`）执行，不依赖多 pass。
 - 抬起检测后端（`keypoll.rs`）：使用跨平台库 `device_query 4.0.1`（用户决定：少造轮子，不自己写 Win32/X11 调用）。`DeviceState::new()` 在启动时创建一次，`get_keys() -> Vec<Keycode>` 每次轮询返回当前按下的键，`is_down(dir)` 判断 `Keycode::Left`/`Keycode::Right` 是否在列；Windows/Linux(X11)/macOS 同一套代码。Linux 查询全局键状态需要 X 会话（Xorg/XWayland）；纯 Wayland 无此能力 → `is_down` 返回 `None`，`poll_hold` 退化为「按下即跳一次」（无按住连跳）。
 - 首版不做前台窗口检查（device_query 不提供，自己写要回退到平台 API，与用户要求相悖）；按住期间切走再松开会按普通抬起处理（短按跳一次/长按结束），记录为已知边界。
 - 验证：`HoldState` 状态机用注入时钟与 `is_down` 闭包写单测（短按、500ms 边界、长按多拍、反向、取消、聚焦/通知）；M2 在 Windows 与麒麟 X11 真实窗口各手动验证一轮。

### 5.6 下拉与选择控件的受控绑定

旧版用 `Button::dropdown_menu` + `PopupMenuItem::checked`，每个下拉是一个无状态按钮，选择后回调改值。CPUI 的 `ui.select(&mut V, &[(V,T)])` 是受控选择：绑定值等于选中项、点击项即写回。逐项映射：

- 全局档位：`V = i64`，`self.global_step`，选项 `[(10,"10s"),(30,"30s"),(60,"60s"),(120,"120s")]`。
- 叠加步长：`V = u32` 索引或 `String` 标签（"0.1" 等），存储 `overlay_step: f64`；用 4 项固定标签映射到 `overlay_steps()`。
- 全局倍速：旧版标签 `global_speed_label` 是下拉显示状态（单路改倍率不回写它）；保留该语义：`V = String`（如 "1.0×"），`options = model::preset_rates()`，`changed()` 时 `global_speed_label = 值`，`parse_rate` 成功后 `set_all_rates(rate)`。
- 单路档位：选项来自 `settings.steps`（原字符串）；选中后 `parse_step` 写 `slot.step_seconds`；若当前 `step_seconds` 不在列表（设置改过），受控值找不到选项：实现时维护每个 Select 的 `V = usize` 索引并同步（当前值匹配第 k 项；找不到时在选项尾部临时追加当前值项）。
- 单路倍速：`settings.rates` 同理，`parse_rate` 写 `slot.base_rate` 并用 `effective_rate(base, overlay)` 调 `player.set_rate`。`V` 用索引并在 global 变更后按 `{:.2}×` 匹配同步。
- 下拉统一用 `ui.select`（用户决定：怎么简单怎么来），不做 `dropdown_menu` 对比。
- 按钮 tooltip：`ui.button(...).tooltip("…")`（悬停或键盘聚焦显示，Escape 关闭）。

## 6. 风险、限制与预案

### 6.1 键盘：CPUI 无抬起事件 → 补充 `keypoll.rs` 轮询层

 - 事实：CPUI 0.4.3 Windows 后端对每个 `KeyboardInput(Pressed)` 都调 `key(&event)`，不检查 `repeat`（`view.rs:1429–1432`）；`Input.keys/shortcuts` 每帧累积所有 Pressed；没有 key-up。OS 自动重复 = 跨帧的多个独立 Pressed。
 - 设计：不改也不扩展 CPUI。按下仍由 CPUI 事件给出（天然带焦点归属与多 pass 消费）；←/→ 的「是否仍按住」由 `keypoll.rs` 经 `device_query` 轮询物理键盘状态得到，`HoldState` 在 `update()` 中驱动（§5.5）。旧版语义保持对等。
 - 限制：纯 Wayland 会话（无 X11/XWayland）无法查询全局键状态 → 退化为按下即跳一次；轮询周期为 `update()` 的 60Hz，释放检测延迟 ≤17ms；全局键状态不区分窗口焦点，但非前台时 CPUI 收不到按下事件、不会 arm；按住期间切走再松开按普通抬起处理。不采用 Linux evdev/uinput（需 root/input 组权限，不适合桌面应用）。
 - 备选：若以后 CPUI 暴露 key-up，可删掉 `keypoll.rs` 与 `poll_hold`，把状态机接回 `ui()`；不阻塞本方案。

### 6.2 多 pass 重入

- 事实：一帧 1–4 个 pass（`MAX_PASSES=4`，`context.rs:1231–1286`）；`clicked()` 等交互结果只在下一 pass 为真；每个后续 pass 前都会 `input.end_frame()`（`context.rs:1251`），清掉 `pressed/released/keys/shortcuts/dropped` 等（`input.rs:1026–1053`）。唯一会在后续 pass 重现的是 `hold_later()`/`release_held()` 扣下再放回的键（`input.rs:916–943, 1009–1023`，同类 #[test] 应覆盖：同一 frame 里先 `a` 后空格，空格只 toggle 一次）。
- 对策：§4.4。实现检查清单：所有 `key_pressed`/`shortcut_pressed`/`dropped_files()` 都必须幂等或带消耗；通知/面板状态切换只做一次；tick/计数/时间推进不在 `ui()`。Host/Offscreen 测试（`Context::frame` 模拟按下—释放）断言「一次按键只切换一次」。

### 6.3 控件行为差异（验收逐项确认）

- CPUI `select` 普通点击保持打开、按住拖动松手选中；GPUI dropdown 是点击项即选。习惯差异，功能等价。
- CPUI Button 没有 `selected`/`xsmall`：选中态用 variant 区分；尺寸用 `small`（或 Theme control_height 调整）。
- CPUI `slider` 新值只在用户交互时写回；程序同步直接改字段不会触发 changed（满足 tick 同步）。
- CPUI `checkbox` 文本为空字符串时的布局/无障碍表现需验证（可用 `.aria_label("选择该文件")`）。
- CPUI 的 hover/pointer 移动只在 hover 改变、按键按住或 `track_pointer` 时请求重绘；分隔带 Canvas 需要 `track_pointer()`。

### 6.4 worker 吞吐（四路 libmpv 软渲染）

- 风险：单 worker 串行四路 `render_bgr0` + 转换；旧 GPUI 版四路 1080p 约 28–29fps（每格约 956×538），已经贴近 33ms 预算。要实测。
- 测量：M1 起在 worker 内记录每路 render 毫秒与周期超时次数；验收输出 p50/p95/max、`dropped`。
- 备选（按顺序，需与用户确认是否纳入首版开关）：
  1. **每路一个 worker 线程**（每槽邮箱独立，天然支持；4 线程各管一路，消除串行叠加）；
  2. 复用像素缓冲/减少分配（需改 `render_bgr0` 返回借用或复用 `MpvInner` 缓冲）；
  3. 降低渲染目标到「不超过视频原始尺寸」并让 CPUI 缩放：**不推荐**，每帧新 Bitmap 会每帧重算缩放，等于把成本从 mpv 挪到 CPUI 且质量更差；
  4. 最后手段才调整验收口径（需用户同意，不得默认）。

### 6.5 Linux / 麒麟路径

- 保留 `mpv_gl.rs` 与 `player.rs` 的「SW 失败 → EGL/OpenGL 2.1 离屏 FBO」回退；麒麟 V10 SP1 X11 + 系统自带 libmpv.so.1.107.0 的验证项不得删。
- 变化点仅两处：GL FBO 输出直接 RGBA（去掉 BGRA swap）；Linux 也按显示尺寸渲染（不再 no-upscale）。
- CPUI 在 Linux 用 softbuffer/X11 SHM 或 Wayland SHM 上屏（无 wgpu、无 EGL 依赖），`vendor/wgpu-hal` 补丁问题随之消失；`mpv_gl.rs` 中「恢复 ES API」的注释删除，调用保留无害。
- M4 在麒麟上做功能验收并记录帧率；验收门槛同样为四路 1080p 窗口 30fps（已确认，达不到再讨论）。
 - 麒麟 VM 已可用（2026-12-26 实测 SSH）：Kylin V10 SP1，Xorg :0 + ukui-session（X11），4 vCPU / 8 GB，系统 `libmpv.so.1.107.0`（/usr/lib/x86_64-linux-gnu），libEGL/libGL 存在，xdotool/xev/xdpyinfo 可用，无 Rust 工具链；Linux 版在 Docker 镜像 `mvplayer-linux-focal-env:rust-1.100.1`（Ubuntu 20.04 + Rust 1.100.1 + X11/Wayland/libmpv-dev 开发包）里构建（用户决定：Windows 本机编译，VM 需要时用容器）。`device_query` 在 X11 会话下工作。

### 6.6 内存

- 每路驻留：邮箱 1 帧 + slot Bitmap 1 帧 + 转换临时 Vec（≤1 帧）。1920×1080 物理窗口四路 960×540 时约 2 MB×2×4 ≈ 16 MB 像素；单路 4K 全窗约 33 MB×2；上限 clamp 3840×2160。
- `Arc<[u8]>` 由 worker 生成后经邮箱移交 UI，`Bitmap::from_rgba` 移动该 Arc（不复制）；旧 Bitmap/旧 Arc 替换后释放。
- 不得在 UI 线程保留旧帧池（否则内存按帧累积）；`slot.frame` 只存最新一帧。

### 6.7 CPUI 版本与 API 稳定性

- CPUI 0.4.3 发布于 2026-12-21，API 仍可能快速变动：Cargo 固定 `=0.4.3`；升级前跑单测 + Offscreen 冒烟 + 四路 bench。
- 遇到上游 bug（如 image 缩放缓存、Canvas 命中、select 行为）先在 `F:/programing/temp_project/projects/cpui-4k-player` 做小复现，再决定绕行/报 issue；不允许静默改 CPUI 源码进入构建（本地 patch 需评审并记录）。

### 6.8 视觉差异

- 主题色板 1:1 映射（§7），但控件高度、圆角、字体度量由 CPUI 决定：接受「同配色、同布局、同文案」的功能对等，不追求像素对等。

### 6.9 图标

- 所需图标均能在 cpui-icons 0.4.3 找到：Plus、History、Settings、Minus、Play、Pause、Close；布局 7 个用近似替代（§5.2）。
- 若要布局字形与旧版完全一致：用 `Painter::rect/line` 在按钮内 16×16 canvas 自绘，或预生成 7 个 RGBA 小位图作 `IconSource::Bitmap`（`From<&Bitmap>`）。首版不做。

## 7. 主题映射

`theme::theme() -> cpui::Theme`：以 `Theme::dark()` 为底（`with_base_color`/`with_accent`/`with_font_size`/`with_radius` 可链式改），并把旧版 Fyne 色板映射到 CPUI 语义字段：

| 旧常量（theme.rs） | 值 | CPUI Theme 字段 |
|---|---|---|
| BG | 0x17181A | `background` |
| TEXT | 0xD7D9DD | `foreground` |
| LINE | 0x2A2D31 | `border`（`border_strong` 可用 0x3A3F45） |
| PANE | 0x1E2023 | `muted`（卡片/窗格/输入底色）；`surface` 视 CPUI 控件规范微调 |
| CHROME | 0x1A1C1F | `secondary`（工具栏/底栏） |
| MUTED | 0x8A8F98 | `muted_foreground` |
| ACCENT / hover / active / fg | 0x5B8CFF / 0x709BFF / 0x4C7BF0 / 0x0A0B0D | `accent` / `accent_hover` / `accent_active` / `accent_foreground` |
| HOVER | 0x23262A | 自定义常量或 secondary hover 变体 |
| empty_border / checkbox_border | 0x34383D / 0x3A3F45 | 自定义常量 |
| accent_weak | 0x5B8CFF@0.16 | `selection` / 自算颜色（chip、选中行） |
| chip_bg / hud_bg / scrim | 0x0A0B0D@0.55/0.62/0.60 | 自定义颜色（overlay 绘制用） |

其他：`font_size = 13`（`with_font_size(13)`）；`radius = 3`、`radius_lg = 4`；关闭动画（`motion = 0` 或 `with_motion_effect(..., false)`）以贴近旧版静止风格（如用户喜欢可开）。字体用 CPUI 默认（Windows：Segoe UI + 微软雅黑 fallback），与旧版 gpui-component 默认近同；不嵌入字体。文本尺寸沿用旧版 11/12/13；时间文本加 `.tabular_nums(true)`。

## 8. 里程碑与验收

| 阶段 | 内容 | 验收（可检查） | 预估 |
|---|---|---|---|
| M0 脚手架 | 新 crate；复制 6 个复用模块与单测；`video.rs` 帧类型；空窗口 + 工具栏 + 主题 | `cargo test --lib` 18/18；`cargo build --release` 通过；窗口 1280×800 居中、标题/暗色主题；`cargo tree` 无 GPUI/wgpu | 0.5 天 |
| M1 单路闭环（Windows SW） | worker→邮箱→60Hz pacer→update 取帧→Bitmap 1:1 绘制；单路暂停/播放；统计 JSON | 1080p 单路 1:1 窗格：shown≈30fps、paint 记录、位图物理尺寸==窗格物理内框（日志断言）；无视频时显示空位；移除路后无残留帧（epoch 生效） | 1 天 |
| M2 交互补全 | 七布局 + 拖动分隔；HUD 全部控件；进度条拖动/seek；倍速/叠加/档位；键盘（take_key 规则）；拖放；通知；文件面板；关闭保存历史 | 逐条 §1.1 对等清单；Offscreen 冒烟：点击布局按钮、空格只切换一次、输入框聚焦时全局键被屏蔽、设置保存校验；手动：Space/1–7/←→/拖分隔/拖放文件/Esc | 2–3 天 |
| M3 面板与持久化 | 历史面板（两页）、设置面板、组合记住/恢复；底栏；tooltip | 历史续播、5 秒保存、组合等待/去重/缺失提示、设置归一化等沿用单测 + 新增 files.rs 单测；手动场景表通过 | 1–2 天 |
| M4 性能验收 | 迁移 bench 脚本；`MVPLAYER_STATS` 统计；Windows 3×12s 每组；麒麟 X11 验证 | §1.2 主用例通过（四路 1080p→1920×1080 物理、60Hz、dropped=0、最慢 ≥29fps）；报告写入 `bench/results/`；4K 组只记录；麒麟功能验收记录 | 1–2 天 |
| M5 收尾 | README；清理临时试验代码；向用户汇报差异 | README 审阅通过；结果 CSV/JSON 入项目；未提交 git（由用户决定） | 0.5 天 |

依赖关系：M0 → M1 → M2 → M3 → M4 → M5；M1 的 worker 测量结果可能触发 §6.4 备选（每路 worker 线程），该改动限定在 `video.rs`/`AppState::start`，不影响 UI 设计。

## 9. 验证与测试计划

1. **保留的 18 个单测**：layout(5)、model(4)、combination(5)、storage(4)；测试临时目录在项目 `.dsh-tmp` 下（`storage.rs:384–392`）。
2. **新增纯逻辑单测**：`files.rs`（目录过滤/排序/选择/合计、导航失败保持）；`video.rs` 的 RGBA 转换函数（bgr0→RGBA、alpha、奇偶尺寸、零尺寸拒绝）；§5.5 的按键节流状态机（纯函数，注入 `Instant`）。
3. **CPUI Offscreen / Host 冒烟**（无窗口可跑；`Context::new(Theme)`、`Offscreen::new(w,h,scale)`、`Context::frame(&mut off, &mut app)`）：
   - 输入模拟：`ctx.input.pressed=true` → frame；`pointer=Some(按钮中心)`；`released=true` → frame，断言布局切换/面板打开；
   - 键：`ctx.input.push_key(Key::Space)` → frame → 断言暂停状态只翻转一次；`push_shortcut(Shortcut::new('3'))`；填充文本用 `input.text`；
   - 像素冒烟：snapshot 非全空白、工具栏区域颜色 = CHROME；
   - 面板：打开行为与 Esc 关闭；输入聚焦用 `ui.focus` 模拟后空格不触发全局。
4. **手动验证**：真实窗口启动、Space 暂停后两张截图客户区 0 像素变化（旧 `.dsh-tmp` 的 diff 脚本可复用）、Esc 关面板/通知、拖放文件、分隔拖动、文件浏览打开、历史续播、组合恢复、设置保存校验。
5. **性能**：`bench.ps1` 改自 `cpui-4k-player/bench/bench4pane.ps1`：外部 PowerShell 采样进程 CPU/WorkingSet（无子进程，直接采 app 树）、校验窗口物理尺寸、读取 `MVPLAYER_STATS` JSON；每组 3 次做均值/最值；结果与旧版四路 FFmpeg 数据分开呈现，不混口径。

## 10. 用户已确认的决定（2026-12-26，m01159）

1. **工程目录**：`F:/programing/mvplayer-cpui`。
2. **性能验收口径**：§1.2 全部批准；麒麟 VM 也要四路 30fps 门槛，确实达不到再讨论。
3. **按键抬起**：用跨平台库 `device_query 4.0.1`，不自己写平台 API（§5.5、§6.1）。
4. **顺带修正项**：设置面板两处文案照改；`history=false` 时「清除历史」也要落盘（§1.3）。
5. **统计探针与最小窗口**：由实现方决定 → 加入 `MVPLAYER_STATS`（仅环境变量开启）与 `Options::min_size(720, 480)`。
6. **下拉控件**：统一 `ui.select`，怎么简单怎么来。
7. **构建方式**：Windows 本机编译；Linux 版用 Docker 复用镜像 `mvplayer-linux-focal-env:rust-1.100.1` 构建后拷到麒麟 VM；Cargo 的 dev profile 设 `debug = 0` 以加快迭代。

## 11. 明确不做 / 待办（后续版本）

- 不使用 CPUI GPU 子图层（等 0.4.3 之后的版本出现视频 API 再评估；届时只替换「帧 → 画面」一段，其余不变）。
- 不迁移旧 `vendor/wgpu-hal`、不保留 GPUI 组件依赖。
- 后续可选优化：窗口最小化时停帧取用；单路 4K 1:1 播放性能记录；自定义布局图标；每路 worker 线程开关默认化。

## 12. 实现后记（2026-12-27）

最终实现与设计稿的差异、实测结论以本节和 `README.md` 为准：

1. **模块布局**：`app_ui.rs` 放在 `src/` 顶层；新增 `files.rs`（文件面板逻辑）、`keypoll.rs`（`device_query` 轮询 + `HoldState`）、`stats.rs`（`MVPLAYER_STATS` 报告）；`theme.rs` 只把旧配色常量映射为 CPUI `Theme`。
2. **渲染 worker 改为每路一条线程**：设计稿的单个 worker 顺序渲染四路实测每路约 9.5ms，四路只能到 26–28fps；改为 `video.rs` 每槽一条 `mvplayer-render-{slot}` 线程、各自找 `jobs` 中匹配的 slot 渲染，并开启 `render_update` 新帧判断（无新帧不渲染）。
3. **面板与通知用 CPUI 原生 `ui.dialog`**（用户 m01269 决定）：模态整窗 + 焦点陷阱，宽 512；打开时全局键不生效；旧的自绘 scrim/卡片方案（§5.4 正文）已废弃。
4. **Linux 需要自建 libmpv 0.34.1**：麒麟系统自带 0.32.0 没有 `MPV_RENDER_API_TYPE_SW`，EGL/GL 回退四路仅 21–25fps 且打印大量 `Failed to open device`。自建 0.34.1（SW 渲染 API）放 exe 同目录并 `kysec_set -n exectl -v trusted` 后四路达到 30fps 门槛。`dist/linux-x86_64/` 已归档 exe 与该 `libmpv.so.1`。
5. **Linux 默认 mpv 选项**：`sws-fast=yes`、`vd-lavc-threads=2`（仅 Linux，可由 `MVPLAYER_MPV_OPTS` 覆盖）。`sws-fast` 是 VM 上从 ~28fps 提到 ~30fps 的关键，`threads≤2` 降低抖动。
6. **GL 回退优化（仅系统 libmpv 0.32 时用到）**：`mpv_gl.rs` 用 `thread_local` 缓存当前 EGL 上下文，`render_opengl_locked` 不再每帧释放上下文，由 `ActiveRender` 的 Drop 在切换任务/线程退出时释放；单路 `make_current` 由 4.8ms 降到 32μs。
7. **性能验收结果**：Windows 四路 1080p/720 窗/竖屏/单路均为 stable30（最慢一路 29.896/29.755/29.912/30.086，dropped 0）；麒麟 VM（1920×996 实际窗口）四项均 stable30（最慢 29.542/29.465/29.950/30.042，dropped 0）；四路 4K 两端均 not_stable（26.034 / 18.170）。数据见 `bench/results/`、`bench/results-kylin/`，完整说明见 `README.md`。
8. **测试**：`cargo test --release` 33 项通过（2026-12-27 修复后；原 31 项 + 分隔带测试 2 项）。麒麟 VM 手动验证了四路画面/HUD、Space 暂停（客户区 0 像素变化）、恢复、数字键切布局、设置与文件面板 dialog、Esc/退出码 0；Windows 未做交互专项验证，仅 bench 自动运行与单测。
9. **新增环境变量**：`MVPLAYER_WINDOW`（逻辑像素 `WxH`）、`MVPLAYER_RUN_SECONDS`、`MVPLAYER_STATS`、`MVPLAYER_MPV_OPTS`、`MVPLAYER_MPV_LOG`、`MVPLAYER_GL_TRACE`。
10. **已知差距**：4K 四路未达 30fps；麒麟依赖随包 libmpv 0.34.1；纯 Wayland 下 `device_query` 可能不可用（←/→ 退化为按下即跳）；未测 DPI 非 100% 的 Linux；未与 GPUI 版同机同口径对比；未做 git 提交。
11. **UI 修复（2026-12-27）**：
    - **横带缺失**：`layout::has_horizontal` 原先只含 TwoH/ThreeQ，四宫格、左一右二、左二右一没有水平分隔带；现补齐为 TwoH/ThreeL/ThreeR/ThreeQ/Four，并新增 `horizontal_span`：TwoH/ThreeQ/Four 覆盖全宽，ThreeL 为右列 `(lw+GAP, w)`，ThreeR 为左列 `(0, lw)`；`hit_test` 的水平命中限定在该 x 范围内，`draw_stage` 按同一范围绘制色带。
    - **交叉点拖动**：`Splitter::Both` 表示横竖带交叉处同时命中；按下后位移超过 3 逻辑像素时按位移较大的轴锁定为 Vertical 或 Horizontal，锁定前光标为 Move，不再同一次拖动同时改两个比例。
    - **tooltip/浮层被遮挡**：CPUI 的 tooltip 与下拉浮层是控件节点另一棵浮动子树，同容器内按声明顺序绘制。`app_ui.rs` 新增 `type Tooltips = Vec<(Response, String)>`；`ui_frame` 中先声明舞台（全部窗格与分隔带），再由 `draw_stage` 末尾统一绘制全部窗格 HUD，随后声明工具栏、占位列、底栏，最后在根容器末尾 `for (response, text) in &tooltips { ui.tooltip(response, text); }` 一次性声明全部 tooltip（`draw_toolbar`/`draw_stage`/`draw_hud` 用 `.response()` 收集，旧的在控件处直接 `.tooltip(...)` 会被后续窗格或底栏盖住）。当前 `src/app_ui.rs` 只有这一处 `ui.tooltip` 调用。原生 `select` 下拉仍在 HUD 内联声明，因 HUD 在全部窗格之后绘制，不会被其他窗格遮挡。
    - **验证**：`cargo test --release` 33 项通过；麒麟 VM 用 xdotool 拖动四宫格横/竖带与 ThreeL/ThreeR 横带，截图扫描到 LINE 色带移动到目标行且只在应有列；2026-12-27 用 xdotool 悬停 + 截图白色 tooltip 连通区域扫描：上排 HUD 播放/前进/移除/档位/倍速 tooltip 局部 y 364–391（28px 高，跨过下排窗格上沿 y≈373.5），下排 HUD 档位/倍速/移除 tooltip 局部 y 687–714（28px 高，压在底栏 y 692–720 上），工具栏布局（单路时「独占（1）」）与设置 tooltip 局部 y 41–68 均完整；HUD 档位/倍速下拉在上排、下排、左列完整可见（底部向上翻转）。
12. **左右键不跳进度修复（2026-12-27）**：`keypoll::advance_hold` 返回的 `HoldAction::ShortPress`/`Step` 原先带的是方向 `±1`，而 `app.rs::poll_hold` 把该值当作毫秒传给 `seek_all`，键盘实际只跳 ±1ms（顶栏 «/» 直接传 ±10000 正常）。改为返回 `dir * HOLD_STEP_MS`（±10_000ms），单测期望同步更新；删除排查用的 `MVPLAYER_KEY_DEBUG` 日志。麒麟 VM 单路 30s 片源验证：短按 → 从 00:06 跳到 00:17，短按 ← 回到 00:08，按住 1.2s 连续跳档到片尾（截图 HUD 00:30/00:30），mpv 日志显示 `Run command: seek` 目标 29.5s；`dist/linux-x86_64/mvplayer-cpui` 已更新为修复版。
    - **Windows 按住无效**：CPUI 的 winit 后端在 Windows 上把键盘自动重复的每个 `Pressed` 都当新按下事件（`src/app/view.rs:1429`，未检查 `event.repeat`），`handle_keys` 每次调用 `begin_hold` 都会重设 500ms 计时，于是按住期间永远不会触发 `Step`，松开时才走 `ShortPress` 跳一次。`HoldState::start` 改为同方向已按住时不重置计时（`keypoll.rs`），新增单测「自动重复不重置连跳计时」；`cargo test --release` 34 项通过，Windows release 已重建（2026-12-27 10:38），用户确认按住连续跳转正常；Linux 版同步重建。
