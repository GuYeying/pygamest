# pygame_gui

(快速上手)=

egui 即时模式 GUI——**独立顶层模块**（`import pygame_gui`；非
`pygame.*` 子模块）。接口定约为"第三方库等价物，不 pygame 化"——
控件方法名 = egui 原生词汇。

```python
import pygame_gui

class HUD(pygame_gui.UiBase):
    def __init__(self):
        self.hp = 100

    def draw(self, ui):
        ui.heading("状态")
        if ui.button("回血"):
            self.hp = 100
        self.hp = ui.slider_f32("HP", self.hp, 0, 100)

def main():
    screen = pygame.display.set_mode((800, 600), gui=True)
    hud = HUD()
    while True:
        for e in pygame.event.get():
            pygame_gui.event(e)          # 显式喂事件——不喂则无输入
            if e.type == pygame.event.QUIT:
                return
        with screen.render() as t:
            t.draw_ui(hud)               # 恒在游戏内容之上
        ...
```

## <span class="c-func">初始化</span>

egui 随 `pygame.display.set_mode(..., gui=True)` 自动装配——建
Context / 输入桥 / 绘制端，无独立 init 函数。不传 `gui=True` 即
无 gui，不用界面的脚本零额外启动开销。

装配 **不自动捕获事件**——输入需 `event(e)` 逐条显式喂
（捕获行为在数据流层完全可见）。CJK 字体自动注入（Windows msyh /
Web cjk.ttf / Android 系统候选链，miss 回退系统探测——仅桌面）。

#### <span class="c-func">event(e)</span>

逐条喂事件——在 `pygame.event.get()` 循环内调用。pygame 事件 → 引擎
事件**全保真重建**（`e.mod` KMOD 位 → 完整修饰键，egui 快捷键可用；
鼠标键 1..5 → 左/中/右/后退/前进）；egui 无关变体（quit / touch /
user…）静默 no-op。

#### <span class="c-func">wants_pointer() -> bool</span>

egui 是否想要指针输入（游戏让位判断）。未初始化 = False。

- :rtype: bool

#### <span class="c-func">wants_keyboard() -> bool</span>

egui 是否想要键盘输入。未初始化 = False。

- :rtype: bool

#### <span class="c-func">shutdown()</span>

撤事件监听 + 卸运行时（幂等）。

#### <span class="c-func">set_scale(ppp) / scale() -> float</span>

**光栅化密度**（pixels_per_point——DPI / 超采样），`1.0` = 原生像素；
`scale()` 回读当前值。**次帧生效**（愿望值语义，帧首对账统一落，
无闪烁）；未初始化时 set 静默、scale 返回 `1.0`。

**不是"UI 放大"**：`points ≡ logical` 定约下 ppp 在合成期按 `1/ppp`
折回逻辑域，UI 在画布上的占位不变——只影响栅格化分辨率（>1 更锐，
<1 更糊、显存更省）。要"控件整体变大变小"用
`set_font_scale(f)`（字阶 + 框径 + 间距 + 滑条长度联动）。

## <span class="c-func">主题（2026-11-25 新增——gui.py 定典）</span>

#### <span class="c-func">set_theme(name) -> bool</span>

主题风格切换：`"dark"` / `"light"`——egui Visuals 全量切换；未识别名/
未初始化 = False。次帧生效。

#### <span class="c-func">style_override(accent=None, bg=None, rounding=None, item_spacing=None, button_padding=None, font_size=None) -> bool</span>

**当前主题全定制覆盖**（kwargs 任意子集，叠加在当前主题之上）：

| 参数 | 形态 | 说明 |
|---|---|---|
| `accent` | `(r,g,b,a)` 0..255 | 强调色（选中/激活/悬停按钮/淡底联动） |
| `bg` | `(r,g,b,a)` | 面板/窗口底色（extreme 底联动 0.6 倍） |
| `rounding` | float 像素 | 全局圆角（窗口/菜单/五种控件态，clamp 0..32） |
| `item_spacing` | `(x, y)` | 控件间距 |
| `button_padding` | `(x, y)` | 按钮内边距 |
| `font_size` | float 像素 | 正文字号（Button ×1.1 / Heading ×2.0 联动，clamp 8..48） |

#### <span class="c-func">style_reset()</span>

清除全部定制覆盖——恢复当前主题基线（dark/light 由 set_theme 记忆位
决定）。正典用法见 `pure_examples/gui.py` 主题分页（四预设按钮 +
归零）。

```{note}
[v3 缓议] egui::Window / SidePanel / TopPanel（ctx 级多面板——现架构 =
透明 CentralPanel 单通道定约）；Ui 内嵌游戏纹理（ui_image——需引擎层
Surface 回读口）。此二者为架构级扩展，非词汇缺口。
```

## <span class="c-class">类</span>

### <span class="c-class">UiBase —— 面板基类</span>

面板 = `UiBase` 子类实例（isinstance 强制校验，鸭子类型不放行）——
必须实现 `draw(self, ui)`；面板状态与游戏对象经**实例属性**捕获。

##### <span class="c-func">draw(ui)</span>

每帧 UI 构建回调（框架注入 `ui` 调用）；基类实现直接抛
`NotImplementedError`。

### <span class="c-class">Ui —— 控件宿主（框架注入）</span>

`panel.draw(ui)` 的回调参数——**不可手工构造**（不挂模块命名空间）。
**仅在 draw 回调栈内有效**，勿跨帧持有（回调外任何方法报 TypeError）。

##### <span class="c-func">heading(text) / label(text)</span>

一级标题 / 文本标签。

##### <span class="c-func">button(text) -> bool</span>

按钮——本帧被点击 = True。

- :rtype: bool

##### <span class="c-func">separator() / add_space(px)</span>

分隔线 / 留白（像素）。

##### <span class="c-func">checkbox(text, checked) -> bool</span>

复选框——返回新状态。

- :rtype: bool

##### <span class="c-func">slider_f32(text, value, min, max) -> float</span>

滑条——返回新值。

- :rtype: float

##### <span class="c-func">text_edit(text) -> str</span>

单行文本框——返回本帧内容。每帧以传入值重置——值状态由
脚本侧保存。

- :rtype: str

##### <span class="c-func">radio_group(options, selected) -> int</span>

单选组——返回本帧选中序号。

- :rtype: int

##### <span class="c-func">selectable(text, selected) -> bool</span>

可选行——本帧被点击 = True。

- :rtype: bool

##### <span class="c-func">progress_bar(fraction)</span>

进度条（`0.0`..`1.0` 自动钳制，带百分比文本）。

##### <span class="c-func">drag_f32(text, value, speed=None, min=None, max=None) -> float</span>

数值拖拽（text 作前缀标签；`min` / `max` 同时提供才启用范围钳制）。

- :rtype: float

##### <span class="c-func">combo_box(label, options, selected) -> int</span>

下拉选择——返回本帧选中序号。同 `label` 的两个下拉共享
内部 id——`label` 须全局取唯一名。

- :rtype: int

##### <span class="c-func">horizontal(callback=None) / vertical(callback=None)</span>

水平 / 垂直布局，双形态（horizontal 为 `UiRegion` 的 with 形态，
vertical 对偶同款）：

```python
def draw(self, ui):
    with ui.horizontal():
        ui.label("HP:")
        ui.progress_bar(self.hp / 100)
    ui.vertical(lambda v: v.label("回调形态纵向区"))
```

##### <span class="c-func">scroll_area(cb)</span>

垂直滚动区（**仅回调形态**——clip 计算须闭包内同步完成，egui 即时
模式本质）。

##### <span class="c-func">group(cb)</span>

边框组（**仅回调形态**；Frame 闭包域）。

##### <span class="c-func">collapsing(text, default_open, cb)</span>

折叠头（**仅回调形态**；展开状态 id 从文本派生——同文本跨帧记忆）。

##### <span class="c-func">monospace(text) / strong(text) / small_heading(text)</span>

等宽 / 加粗 / 小型加粗标题文本。

##### <span class="c-func">colored(text, r, g, b, a=255)</span>

彩色文本（0..255 非预乘语义；`a` 可省略）。

##### <span class="c-func">button(text, tip=None) -> bool</span>

按钮（tip = 悬停提示文本，可省略）。

##### <span class="c-func">spinner(size=None) / hyperlink(text, url)</span>

转圈指示（size = 直径像素，可省略）/ 超链接。

##### <span class="c-func">password(text) -> str / text_edit_multiline(text) -> str</span>

密码单行框（掩码显示）/ 多行文本框（均返回本帧内容——值状态由脚本
侧保存）。

##### <span class="c-func">slider_int(text, value, min, max) -> int</span>

整数滑条（数量 / 档位属性；返回本帧值）。

##### <span class="c-func">drag_int(text, value, speed=None, min=None, max=None) -> int</span>

整数拖拽（返回本帧值）。

##### <span class="c-func">color_edit(r, g, b, a=None) -> (r, g, b, a)</span>

颜色编辑器（非预乘 0..255；返回本帧值——工具面板配色用）。

### <span class="c-class">UiRegion —— with 布局区</span>

`ui.horizontal()` 无参形态的返回物（仅供 `with`；不可手工构造）。
`__exit__` 回填父光标（不抑制块内异常）；跨帧持有报 TypeError。

## <span class="c-func">会话集成 —— 两条绘制通路</span>

实现本体在本模块，方法宿主在 render 会话对象上。

#### <span class="c-func">t.draw_ui(panel)</span>（t = `with screen.render()` 会话）

窗口绘制通路——**指针交互主目标**（窗口指针直通）。每帧一次；恒在
游戏内容之上、恒单次落屏（帧末统一落屏——HUD 层级语义由结构保证）。
坐标系 = **逻辑画布**（`set_mode` 语义尺寸，与游戏内容同系）。

落哪个窗口由**会话所属的 Screen 决定**，不是恒主窗：多窗下
`with panel.render() as t: t.draw_ui(...)` 画进 `panel` 那扇（尺寸/
格式/事件全按本窗）。所以"A 窗跑游戏、B 窗只挂 GUI"可以直接做——见
[pygame.display 的多窗一节](display.md#多窗下的-gui)。

**限制**：egui Context 是进程级单例，两个窗口同帧都 `draw_ui` 会互相
踩；保险做法是一帧只让一个窗口画 GUI，或串行（一窗 `flip()` 完再画另
一窗）。

- :param panel: 面板（UiBase 子类实例）
- :type panel: UiBase

#### <span class="c-func">t.draw_ui_on_surface(panel)</span>（t = `with surf.render()` 会话）

离屏绘制通路——**纯展示形态**（画中画 / 游戏内面板）：剥除窗口指针
事件，面板显示完全由脚本侧变量驱动（变量驱动定约——交互在游戏侧
判定，传值不回写）。像素即逻辑点（无 DPI 概念）。

- :param panel: 面板（UiBase 子类实例）
- :type panel: UiBase

## 隐式文本输入（跨平台自动——脚本零调用）

egui TextEdit 获焦/失焦 → 平台软键盘自动跟（Android = showSoftInput/
hideSoftInput；桌面 no-op）。实现沉在 egui-starfish-we 桥层
（`take_egui_input_we` / `handle_platform_output_we` 每帧必经路径）——
**纯 Rust 宿主与脚本层同享**，与 resize 同级别的隐式处理：

- **键盘生命周期**：`egui_wants_keyboard_input()` 状态变化 → 自动
  start/stop 软键盘。**帧后同步**（run 之后焦点已定）——获焦与弹键盘
  同帧生效，不滞后（滞后一帧会让 Android 的 showSoftInput 与手势脱钩、
  偶发被系统拒绝）。
- **点外失焦**：主键按下帧记下按点，run **之后**按本帧新焦点裁定——
  按点落在新聚焦控件上 = 移焦（键盘不闪），否则 `stop_text_input`
  失焦、键盘收。**[有意偏离]** egui 上游点击被动区不丢焦（只有点另一
  可交互控件才移焦）——触屏端表现为输入框常亮、软键盘永不收，故本
  实现全平台统一为点外即失焦。**本帧指针事件不剥**：聚焦态下点按钮 /
  另一个输入框 / 空白，第一下即生效（旧实现帧首剥事件 → 第一下必丢）。
- **按键坐标权威**：`event(e)` 的 MOUSEBUTTONDOWN/UP 自带坐标（`e.x`/
  `e.y`）先定标指针位置再喂按键——不依赖最近一次移动（无移动的快速
  点击、触摸合成的 Down/Up 都命中正确位置）。
- **场启动清残留**：软键盘活跃标志是进程级状态——上一场退出时输入框
  若仍激活则残留，新场任意点按会误弹键盘。egui 桥构造期无条件收口
  （每场/每应用新建 State 天然复位）。
- **宿主接线**（Android 嵌入形态）：`isTextInputWanted()` JNI 轮询 +
  `TextInputSurfaceView` 动态编辑器声明——参考宿主 pygamest-dev /
  pygamest-runtime 的 ScriptActivity/MainActivity 同构实现。

**web 路线图**：浏览器侧软键盘呼出属 DOM 域（canvas 非可编辑元素，
浏览器不给键盘）——待 starfish-we web 后端实现 text-agent 模式
（隐藏 input 元素 focus/blur），本隐式链零改动自动生效。
