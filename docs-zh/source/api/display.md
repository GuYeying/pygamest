# pygame.display

窗口与显示模块——创建游戏窗口、控制呈现、管理窗口属性。

```python
import pygame

screen = pygame.display.set_mode((800, 600))

while True:
    # ...绘制...
    pygame.display.flip()
```

## 常量

窗口旗标（`set_mode` 的 `flags` 参数——接受 int 位掩码或
`[旗标, ...]` 列表两种形式）。

| 旗标 | 语义 |
|---|---|
| RESIZABLE | 可拖边缩放（默认已带边框）|
| FULLSCREEN | 全屏铺满显示器 |
| NOFRAME | 无边框 |
| HIDDEN | 创建期隐藏窗口 |
| ALWAYS_ON_TOP | 置顶（桌宠形态）|
| TRANSPARENT | 透明窗口（alpha 0 区域透出桌面）|

注意：渲染后端的选择不在窗口旗标里——通过
[GpuSettings.backends](render.md) 配置。

## 函数

### set_mode(size, flags=0, surface_settings=None, gpu_settings=None) -> Screen

创建游戏窗口，返回 `Screen` 绘制目标。

```python
screen = pygame.display.set_mode((800, 600))

# 全屏 + 可缩放
screen = pygame.display.set_mode(
    (0, 0), [pygame.display.FULLSCREEN, pygame.display.RESIZABLE])

# 省内存形态（运存优化）
gpu = pygame.render.GpuSettings(memory_hints="memory_usage",
                                power_preference="low_power")
surf = pygame.render.SurfaceSettings(desired_maximum_frame_latency=1)
screen = pygame.display.set_mode((800, 600), gpu_settings=gpu,
                                 surface_settings=surf)
```

- size —— 逻辑尺寸；`(0, 0)` 配 FULLSCREEN 表示使用显示器原始分辨率
- flags —— 窗口旗标（见常量表）
- surface_settings —— 表面/交换链配置
  （[pygame.render.SurfaceSettings](render.md#surfacesettings-表面交换链配置)——
  仅首次 GPU 装配时消费）
- gpu_settings —— GPU 装配配置
  （[pygame.render.GpuSettings](render.md#gpusettings-gpu-装配配置)）
- gui —— 传 `True` 时装配后自动初始化 pygame.egui 界面系统
  （[pygame.egui](pygame_gui.md#快速上手)）；不传即无 gui，不用界面
  的脚本零额外启动开销。默认 `False`
- 返回 `Screen` 对象

**平台装配差异**：桌面端在本调用内完成 GPU 装配；Web 端无阻塞模型，
本调用只发起窗口请求（配置走构建期通道）；Android 在引擎门面先行
装配。重复调用 `set_mode` 不会重新装配 GPU，仅按请求调整窗口。

**调用顺序**：依赖 GPU 的调用（`render()`、`render.access()` 等）
必须在 `set_mode` 之后——顺序错误会收到明确的运行时错误提示。egui
界面由 `set_mode(..., gui=True)` 自动装配，不再单独初始化。

### flip()

将本帧绘制结果呈现到屏幕。主循环每帧末尾调用一次：

```python
while True:
    # ...绘制...
    pygame.display.flip()
```

### quit()

关闭显示，回收窗口资源。之后可再次 `set_mode` 重开。

### set_caption(title)

设置窗口标题文字。

```python
pygame.display.set_caption("我的游戏")
```

### set_opacity(opacity)

设置窗口整体不透明度，`0.0`（全透明）到 `1.0`（不透明）。
与 `TRANSPARENT` 创建旗标正交：后者让 alpha 0 区域透出桌面，
前者调整整个窗口的不透明度。

### set_orientation(orientation)

请求屏幕方向。取值：`"portrait"` / `"landscape"` /
`"sensor_portrait"` / `"sensor_landscape"` / `"sensor"` /
`"full_sensor"` / `"unspecified"`（语义同 Android ActivityInfo 常量）。

```python
pygame.display.set_orientation("sensor_portrait")   # 竖屏应用
```

Android 上即时生效（运行时覆盖清单文件的初始方向设置）；
桌面与 Web 平台为空操作（跨平台脚本无需分支判断）。

### map_point(x, y) -> (lx, ly)

把物理像素坐标转换为逻辑中心系坐标（原点屏幕中心、y 向上）。
处理原始触点或外部坐标输入时使用——常规事件流中的坐标已自动映射，
无需调用。

## 多窗口（仅 Windows）

在主窗口之外创建额外的渲染窗口。需要构建时启用 `multi-window`
feature（Linux / macOS / 移动 / Web 构建不支持）；运行时同样校验，
不支持时 `create_window` 抛 `RuntimeError`。

每个窗口是一个独立的 `Screen`：自己的交换链、自己的尺寸与逻辑画布、
自己的 `render()` 会话与 `flip()`。**GPU 设备是共用的**——所有窗口挂在
同一块 device / queue 上，材质、纹理、绑定组可以跨窗口直接用。这也是
唯一可行的装配方式：多窗各自新建设备会导致跨设备提交，轻则静默不出
图，重则 wgpu 找不到 `CommandBuffer` 直接 panic。

### create_window(size=(400, 300), flags=0, id="win2") -> Screen

创建副窗口并返回新的 `Screen` 绘制目标。

- size —— 客户区尺寸（物理像素；`NOFRAME` 下即窗口外框）
- flags —— 窗口旗标，取值同 `set_mode`
- id —— 窗口标识；`"main"` 为主窗保留，id 冲突抛 `RuntimeError`

副窗与主窗能力对等：`render()` / `render_depth()` / `raw_render()` /
`fill` / `blit` / `draw_ui` / `flip()` / `get_size()` / `probe()` /
`occlusion_probe()` 全部可用。唯一例外是 `raw_compute()`——计算管线
会话当前仅主窗。

```python
main = pygame.display.set_mode((640, 480))
panel = pygame.display.create_window(size=(420, 320), id="panel")

with main.render() as t:
    t.fill((18, 20, 26))
main.flip()

with panel.render() as t:
    t.fill((30, 30, 40))
panel.flip()
```

### 窗口管理

建出来的窗口是**常驻**的（引擎没有销毁 API）——"关闭"语义 = 隐藏，
"打开" = 显示 + 置前。全部按 id 定位，`"main"` 即主窗。

| 函数 | 说明 |
|---|---|
| `set_window_visible(id, visible)` | 显隐切换 |
| `get_window_visible(id)` | 读回可见性；`None` = 该 id 没有窗口 |
| `set_window_pos(id, x, y)` | 移动窗口外框左上角（物理像素）|
| `set_window_size(id, w, h)` | 改客户区尺寸（物理像素）|
| `focus_window(id)` | 抬到最前 + 抢焦点（并强制可见）|
| `set_window_title(id, title)` | 改标题（`NOFRAME` 下仅 Alt+Tab / 任务栏列表可见）|
| `window_count()` | 已建窗口数（含主窗）|

坐标与尺寸都是**物理像素**，不经过 DPI 逻辑缩放——175% 缩放的屏幕上
`set_window_pos(60, 60)` 得到的窗口外框就在 (60, 60)。

```python
pygame.display.set_window_visible("panel", False)      # 先藏起来
pygame.display.focus_window("panel")                   # 弹出（自动可见 + 置前）
pygame.display.set_window_pos("panel", 200, 120)
pygame.display.set_window_size("panel", 480, 360)
pygame.display.set_window_title("panel", "控制面板")
print(pygame.display.window_count())                   # 2
```

id 不存在时（没建过或拼错）管理器抛 `RuntimeError`；`get_window_visible`
例外，返回 `None`。

### 多窗下的 GUI

`draw_ui(panel)` 画到**当前会话所属窗口**——`with win.render() as t:`
里的 `win`，不是恒主窗。所以「A 窗渲染游戏画面、B 窗渲染 GUI」可以
直接做：

```python
with main.render() as t:
    t.fill((18, 20, 26))
    # ...游戏内容...
main.flip()

with panel.render() as t:
    t.fill((24, 24, 34))
    t.draw_ui(ControlPanel())
panel.flip()
```

**一个限制**：egui 的 Context 是进程级单例。两个窗口在**同一帧内**都
调 `draw_ui` 会共用同一个 Context 和中间面，结果不可预期。安全做法是
一帧只让一个窗口画 GUI，或者串行——一个窗口 `flip()` 完再画另一个。

**输入**：副窗的指针 / 键盘事件进同一条事件流（`pygame.event.get()`），
但 `pygame.egui` 的坐标映射按主窗逻辑尺寸换算，副窗做 GUI 交互需要
按本窗尺寸自行换一遍。

## Screen 对象

`set_mode` 与 `create_window` 返回的绘制目标。多窗下每个 `Screen` 对应
一个窗口，各自的 `render()` / `flip()` / `get_size()` 只看自己那一扇。

#### render()

with 会话入口——进入时开启渲染通道，退出时打包提交本帧绘制。
绘制命令走 [pygame.gfxdraw](gfxdraw.md)、[pygame.font](font.md) 等
模块：

```python
with screen.render() as r:
    r.fill((28, 34, 46))
    pygame.gfxdraw.draw_batch(
        r, pygame.gfxdraw.gen_rect(100, 50),
        transform=pygame.math.mat4_translation(60, 35, 0))   # 中心锚摆位
```

#### ~~set_camera(cam)~~ 已删除

会话级相机状态机 2026-12-03 退役——相机改为**绘制参数**，逐次传给
`pygame.gfxdraw.draw_batch(f, buf, camera=cam)` 等绘制 API；不传 =
像素正交（中心原点、y 向上，按逻辑尺寸）。详见
[pygame.gfxdraw](gfxdraw.md) 的「相机参数」节。

```python
cam = pygame.render.game_camera_perspective(
    58.0, 800, 600, 800, 600, 0.1, 300.0)
with screen.render_depth() as r:
    pygame.gfxdraw.draw_batch(r, buf, transform=spin, camera=cam)   # 3D
    pygame.gfxdraw.draw_surface(r, hud, transform=pos)             # 2D HUD
```

#### get_size() -> (width, height)

返回当前逻辑尺寸（Web 响应式画布下跟随页面布局变化）。

#### raw_render(depth=False) -> RawPass

底层直绘会话——`with screen.raw_render() as p:` 记录自定义管线命令
（[pygame.render](render.md)），帧收尾时回放，绘制在常规内容之上。

```python
with screen.raw_render(depth=True) as p:
    p.set_pipeline(voxel_pipe)
    p.set_bind_group(0, voxel_bind)
    p.draw_mesh(voxel_mesh)
```

#### raw_compute() -> RawCompute

计算管线会话（独立 compute pass，帧收尾回放）。**当前仅主窗**——副窗
调用抛 `RuntimeError`（多窗 compute 面未接线）。

#### occlusion_probe(count) -> OcclusionProbe

遮挡查询探针——在 GPU 上问"这个东西真的会被挡住吗"，用于视锥/距离
粗筛之后的精筛（决定要不要画高模、要不要跑动画）。`count` = 槽位容量，
建时定死。

**两条时序前提**（GPU 物理约束，不是设计选择）：

- **提交必须在场景 pack 之后**——探针的深度是承接场景内容的，场景没画
  完就没有遮挡物；在 `with` 块内调 `test()` 会直接返回 `False` 并告警。
- **结果永远是上一帧的**——要等 GPU 跑完 + 回读。

```python
probe = screen.occlusion_probe(64)

with screen.render_depth() as r:
    r.fill((10, 11, 18))
    pygame.gfxdraw.draw_batch(r, wall, camera=cam)
    pygame.gfxdraw.draw_batch(r, sphere, camera=cam)

# 会话退出（pack）之后、flip 之前
probe.test([(0, bbox, mvp)], camera=cam)

# 下一帧任意位置
visible = dict(probe.results())      # {0: False, 1: True, ...}
if visible.get(obj.id, True):        # 没结果就当可见，宁可多画
    ...
```

详见 [pygame.render](render.md) 的「OcclusionProbe」节。

## 桌宠能力位

三组窗口系统能力开关（桌宠 / 悬浮件形态配套）。全部为构建期 feature
门控：未启用对应 feature 的构建没有这些 API；启用后不支持的平台
运行时抛错。

| 能力 | feature | Windows | macOS | Linux | web / 移动 |
|---|---|---|---|---|---|
| 鼠标穿透 | click-through | ✅ | 空操作 | 空操作 | 抛错 |
| 任务栏隐藏 | skip-taskbar | ✅ | ✅ Dock 级 | 空操作 | 抛错 |
| 系统托盘 | tray | ✅ | ✅ | ✅ ksni | 抛错 |

#### set_click_through(enable)

鼠标事件穿透开关——开启后点击落到下层窗口。注意：穿透后本窗口收
不到任何鼠标事件，恢复需要脚本逻辑或外部通道。

#### get_click_through() -> bool

返回当前是否处于鼠标穿透状态。

#### set_skip_taskbar(enable)

任务栏 / Dock 隐藏开关。Windows 切换工具窗位 `WS_EX_TOOLWINDOW`
（**Alt+Tab 一并隐藏**）；macOS 使用 Dock 级策略切换。

Windows 上有个必然的副作用：工具窗的边框由系统重画成"细边 + 小标题栏 +
**只剩一个关闭按钮**"，最小化/最大化按钮被系统摘掉。这不是本开关的 bug，
而是工具窗语义——任务栏按钮的消失和边框变样是同一个扩展样式带来的，拆不开。

桌宠要"连关闭按钮也不要"，就再加 `NOFRAME`（运行时调一次 `set_mode`
即可，幂等）：整条标题栏消失，窗口只剩画面。

圆角上本开关**默认给方角**（工具窗本来就只有小标题栏 + 关闭按钮，再叠
DWM 圆角观感很乱）：开的时候等价于调一次 `set_corner_radius(0)`，关的时候
把圆角偏好交还系统（`DWMWCP_DEFAULT`）。要圆角就在它之后再显式设。

```python
pygame.display.set_skip_taskbar(True)                    # 任务栏 + Alt+Tab 里消失
pygame.display.set_mode((800, 600), pygame.display.NOFRAME)   # 顺手去掉整条标题栏
pygame.display.set_corner_radius(18)                     # 想要圆角自己设（物理像素）
```

#### get_skip_taskbar() -> bool

返回当前是否任务栏隐藏。

#### set_corner_radius(radius)

窗口圆角半径，单位**物理像素**，`0` = 直角。跨平台口子：不支持的平台是
**空实现**（调用不报错，读回恒 0），所以脚本写一套代码即可跨平台运行。

Windows 上的实现分两步：先关掉 Win11 对所有顶层窗口的"默认圆角"
（`DwmSetWindowAttribute` + `DWMWCP_DONOTROUND`），`radius > 0` 时再用
`SetWindowRgn` 挂一个圆角矩形裁剪区。三条实际约束：

- **硬边无抗锯齿**：区域裁剪是二值的，屏幕上能看到轻微锯齿。想要平滑圆角
  得自己把内容画进透明窗（`TRANSPARENT`）再用 alpha 画圆角。
- **区域按建区时的窗口尺寸生成**：引擎在 `WM_SIZE` 里自动按新矩形重建，
  `set_mode` 换尺寸、`RESIZABLE` 拖边都不需要调用方重设。
- DWM 原生圆角只有三档（default / round / roundsmall），没有半径参数，所以
  想要任意半径只能走区域裁剪这条路。

```python
pygame.display.set_corner_radius(16)     # 16 物理像素圆角
pygame.display.set_corner_radius(0)      # 回到直角（并清掉裁剪区）
```

macOS / Linux / Web / Android / iOS 目前是空实现（各平台注释里写了落地路径：
macOS 可走 `contentView.layer.cornerRadius`；Wayland 没有窗口级圆角协议，圆角
归合成器或靠透明表面自绘）。

#### get_corner_radius() -> int

返回窗口当前圆角半径（物理像素）；stub 平台恒 `0`。注意它是**上次设置的
值**，不是从 OS 反查——Windows 用区域裁剪，系统侧没有"半径"可读回。

#### set_tray(icon, tooltip="", menu=None)

安装（或替换）系统托盘图标。交互事件经事件系统上浮：左键点击图标 =
`trayclick`、右键 = 弹出菜单、菜单项点击 = `traymenu`、双击 =
`traydoubleclick`（Windows）。

```python
icon = pygame.Surface((64, 64))
with icon.render() as t:
    t.fill((40, 120, 60))
pygame.display.set_tray(icon, "我的桌宠",
                        [("show", "显示"), ("quit", "退出")])
```

- icon —— 离屏 Surface 图标
- tooltip —— 悬停提示文字（缺省无）
- menu —— `[(id, label), ...]` 平铺菜单（缺省或空表 = 纯图标）

#### remove_tray()

移除托盘图标。未安装时为空操作。
