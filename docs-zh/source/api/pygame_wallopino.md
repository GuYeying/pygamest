# pygame_wallopino

```{warning}
⚠️ **使用前必读**：本模块**仅 Windows**，且**编译默认不含**——feature
`wallopino` 门控 + `target_os = "windows"` 编译期把关。构建：
`cargo build --features wallopino`。否则 `import pygame_wallopino` 即
ImportError（其它平台即使开了 feature 也不生成模块）。
```

桌面壁纸绑定——上游 [wallopino](https://github.com/amir-frjn/wallopino)
（0.1.1，MIT——Win32 WorkerW / Progman 层挂载 + 全局输入转发）。把本进程
窗口 reparent 进桌面壁纸层，**排在桌面图标背后**，成为可交互的动态壁纸。
**独立顶层 Python 模块**（`import pygame_wallopino` 直达）。

适配层是本仓 `pygame_wallopino/` 子 crate（path 依赖，不单独出仓——只服务本
绑定面），把上游三处不便外露就地抹平：`platform`
是私有模块 → 换成可名的 `Monitor` 结构；错误类型混用 `windows::core::Error`
与 `Box<dyn Error>` → 统一成 `str`；句柄进出全是 `int`（`isize`），不要求
调用方认识 `windows` crate 的 `HWND`。

```{note}
**坐标系**：`Monitor` 全是虚拟桌面坐标（最左显示器左上角归一化到
`(0, 0)`），物理像素。`mouse_pos()` 相对**所选显示器**左上角。
```

## <span class="c-class">类</span>

### <span class="c-class">Monitor —— 显示器矩形</span>

只读属性：`x` / `y` / `width` / `height`（显示器本体）
+ `work_x` / `work_y` / `work_width` / `work_height`（扣掉任务栏的可用区）。

### <span class="c-class">Wallpaper —— 壁纸会话令牌</span>

`attach()` 的返回值。进程内同时只允许一个会话。

#### <span class="c-func">is_attached() -> bool</span>

`detach()` 之后转 False。

#### <span class="c-func">start_watcher(delay_ms)</span>

开 z-order 看门狗：桌面层级被系统重组（切虚拟桌面 / 切换用户）时自动把
窗口重新挂回正确位置。`delay_ms` 是检查间隔毫秒数。

#### <span class="c-func">stop_watcher()</span>

#### <span class="c-func">detach()</span>

恢复原壁纸并清空句柄。成功后本对象不可再用。

#### <span class="c-func">update_mouse_state()</span>

轮询五个鼠标键状态（每帧调一次）。贴桌面后窗口收不到普通
`WM_MOUSEMOVE` / 按键消息（被图标层挡住），交互要么靠这个轮询，要么用
`forward()` 转发。

#### <span class="c-func">mouse_pos() -> (float, float)</span>

光标位置，相对所选显示器左上角。

#### <span class="c-func">mouse_pressed(i) / mouse_down(i) / mouse_released(i) / mouse_up(i) -> bool</span>

`i`：0 左 / 1 右 / 2 中 / 3 X1 / 4 X2。`pressed` / `released` 是边沿，
`down` / `up` 是当前状态。

#### <span class="c-func">monitor() -> Monitor | None</span>

已选中的显示器。

#### <span class="c-func">is_pre_24h2() -> bool</span>

是否为 24H2 之前的旧桌面层级（影响 z-order 修补路径）。

#### <span class="c-func">handles() -> (progman, workerw, shell_view, engine)</span>

句柄快照（诊断用）。顺序对应桌面层级：`progman`（顶层）→ `shell_view`
（图标视图）→ `workerw`（图标背后的静态壁纸容器）；`engine` 是我们贴上去
的那个。`0` = 未探测到。

#### <span class="c-func">enumerate_monitors() -> [Monitor]</span>

当前会话可见的显示器列表。

### <span class="c-class">Forwarder —— 输入转发会话令牌</span>

`forward()` 的返回值。进程内同时只允许一个。

#### <span class="c-func">pause() / resume()</span>

暂停 / 恢复转发（钩子仍装着，暂停期事件丢弃）。

#### <span class="c-func">is_forwarding() -> bool</span>

#### <span class="c-func">exit()</span>

终止转发会话（卸载钩子 + 停线程）。

## <span class="c-func">函数</span>

#### <span class="c-func">attach(screen=None, monitor=None, static_edge=False) -> Wallpaper</span>

把窗口贴到桌面当壁纸。

- `screen`：`pygame.display.set_mode()` 的返回值；省略 = 主窗（`"main"`）
- `monitor`：显示器序号；省略 = 整块虚拟桌面
- `static_edge`：加 `WS_EX_STATICEDGE` 防止点击后脱离桌面层（tao 类框架
  需要；代价是带一圈边框，wallopino 内部反向缩放补偿）

#### <span class="c-func">forward(screen=None, mouse=True, keyboard=False, target_class=None) -> Forwarder</span>

启动全局输入转发：捕获的键鼠事件被翻译成普通 Windows 消息投给窗口。

`target_class`：目标窗口自身不处理输入时，指定一个窗口类名
（如 `"Chrome_WidgetWin_1"`）搜其子窗口作为实际目标。

#### <span class="c-func">hwnd_of(screen=None) -> int</span>

从 Screen 解出原生 HWND（诊断用）。`screen` 省略取主窗。

#### <span class="c-func">enumerate_monitors() -> [Monitor]</span>

独立枚举显示器（不建立壁纸会话）。内部会给 Progman 发 `0x052C` 强制创建
WorkerW——轻量副作用，可重复调用。

#### <span class="c-func">supports_dynamic_wallpaper() -> bool</span>

#### <span class="c-func">supports_multi_monitor() -> bool</span>

#### <span class="c-func">shutdown()</span>

显式清理（等价于对当前会话调 `exit()` + `detach()`）。

## 硬约束

1. **`AttachWindow` 是 `!Send + !Sync`** —— 上游对象存在 thread_local 里，
   只能在创建它的线程用（正常 Python 脚本都是主线程，无感）。
2. **attach 之后禁止改窗口尺寸** —— 窗口已被 reparent 成 `WS_CHILD` 并按
   显示器尺寸 `SetWindowPos`，再调 `set_mode` 会相对父窗口错位。要改先
   `detach()`。
3. **DPI** —— starfish-we 已声明 `PER_MONITOR_AWARE_V2`；wallopino 的
   `initialize()` 尝试设旧 API，失败后继续。两者都是物理像素，数值一致。
4. **包体** —— `windows` crate 双版本各编一份（wallopino 要 0.61，现有
   cpal 拉 0.62），链接器 GC 后估计涨 1–3MB。
5. **进程异常退出不保证恢复壁纸** —— `detach()` 显式调用才可靠
   （`AttachWindow` 的 Drop 兜底，但异常终止跑不到）。
6. **0.1.1 是 early-stage API** —— 适配层存在的意义就是把上游变动关在
   crate 内。

## 示例

```python
import pygame
import pygame_wallopino as wp

mons = wp.enumerate_monitors()
vw = max(m.x + m.width for m in mons)     # 整块虚拟桌面尺寸
vh = max(m.y + m.height for m in mons)

screen = pygame.display.set_mode((vw, vh), pygame.display.NOFRAME)
w = wp.attach(screen=screen)              # 贴满整个虚拟桌面
w.start_watcher(100)

while True:
    for e in pygame.event.get():
        if e.type == pygame.event.QUIT:
            w.detach()
            raise SystemExit
    w.update_mouse_state()
    mx, my = w.mouse_pos()
    with screen.render() as t:
        ...                               # 画你的壁纸
    pygame.display.flip()
    await pygame.tasks.yield_now()
```

**样张**：dev 仓 `examples/test_examples/wallopino_test.py`——2560×1600
全屏壁纸，实测桌面图标浮在其上（壁纸在图标背后）。
