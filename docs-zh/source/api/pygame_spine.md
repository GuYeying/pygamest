# pygame_spine

```{warning}
⚠️ **使用前必读（两项前置条件）**

1. **Spine Runtimes License**：Spine 运行时与资产的使用须遵守
   [Esoteric Software Spine Runtimes License](https://esotericsoftware.com/spine-runtimes-license)——
   运行时可免费用于产品，但**导入的 `.skel`/`.json` 资产须由正版
   Spine 编辑器导出**（持有有效 Spine 许可证）。
2. **编译默认不含本库**：`pygame_spine` 为 feature 门控的可选模块——
   构建时须显式激活 `features = ["spine"]`（stable 可用），否则
   `import pygame_spine` 即 ImportError。
```

Spine 2D 骨骼动画绑定——上游 [chine](https://crates.io/crates/chine)
（纯 Rust Spine 运行时），适配层 = `pygame_spine` 兄弟 crate（阶段 4；
rapier-starfish-debug 同范式）。**独立顶层 Python 模块**
（`import pygame_spine` 直达）。

```{note}
[接口风格] 上游词汇原生化——SkeletonData / Skeleton / AnimationState
三件套（Spine 惯例即文档，不 pygame 化）。

[坐标系] Spine 原生 y 向上——与引擎中心系同构，零换算直出。

[渲染接入] `render_commands()` = RenderCommand 数据流（page/顶点/uv/
三角索引/tint）——引擎带贴图三角网格 draw 面落地后即接 GPU 管线；
v1 为数据出口（脚本可经 raw_render 自绘或先行消费数据）。

[测试链] `demo_skeleton()` 程序化三骨链（root→arm→hand）——零资产
即可跑通绑定全链。
```

## 典型使用流程

```python
import pygame_spine
import pygame

# 加载（文件读取由 pygame.io 供数——spine 不自行导入依赖文件）
data = pygame_spine.load_json(
    pygame.io.read_text("assets/spine/hero.json"))

# 实例化 + 皮肤
skeleton = pygame_spine.Skeleton(data)
skeleton.set_skin("default")

# 动画状态机
state = pygame_spine.AnimationState()
anim = data.find_animation("walk")
state.set_animation(anim, looping=True)

while True:
    dt = clock.tick(60) / 1000.0
    state.update(dt)
    state.apply(skeleton)
    skeleton.update_world_transform()

    for name, time, iv, fv, sv in skeleton.drain_animation_events():
        if name == "footstep":
            play_footstep_sound()

    with screen.render() as f:
        pages = load_atlas_pages()
        pygame.gfxdraw.draw_spine(f, skeleton, pages)
    await pygame.tasks.yield_now()
```


## <span class="c-func">函数</span>

```{note}
**加载与跨平台 I/O 定约（2026-11-07 核查）**：chine 加载面为
**纯字节/文本入参**（`from_json(&str)` / `from_binary(&[u8])`）——
① spine **不会自行导入任何依赖文件**（loader 零文件系统访问；linked
mesh 解析在加载期由同一份数据完成）；② 当前接口**天然跨平台**（wasm
直接兼容）；③ 文件获取由脚本侧 pygame.io（read_text/read_bytes/fetch）
供数——"我方 I/O 直接写入数据"即既定设计，无需 spine 按路径自行加载。
```

#### <span class="c-func">load_json(text) -> SkeletonData</span>

Spine JSON 导入。

#### <span class="c-func">load_binary(bytes) -> SkeletonData</span>

Spine 二进制导入（.skel）。

#### <span class="c-func">demo_skeleton() -> SkeletonData</span>

程序化三骨链（无资产依赖——绑定/测试链即装即跑）。

## <span class="c-class">类</span>

### <span class="c-class">SkeletonData —— 资产共享面</span>

##### <span class="c-func">find_animation(name) -> Animation | None</span>

按名检索动画（产物直入 `AnimationState.set_animation`）。

##### <span class="c-func">bone_count() -> int / bone_name(i) -> str</span>

骨骼数 / 骨骼名。

### <span class="c-class">Skeleton —— 实例姿态面</span>

#### <span class="c-func">Skeleton(data)</span>

从共享数据实例化（setup pose 起始）。

##### <span class="c-func">set_skin(name)</span>

激活皮肤。⚠️ 校验覆盖 default 皮肤名（chine find_skin 只查命名
skins 表——default 存独立字段）。

##### <span class="c-func">update_world_transform()</span>

世界变换解算（pose 变更后、查询/渲染前调用）。

##### <span class="c-func">bone_world(i) -> (x, y, a, b, c, d)</span>

骨骼世界变换（2×3 仿射 + 世界原点）。

##### <span class="c-func">set_bone_rotation(i, deg)</span>

局部旋转（度）。

##### <span class="c-func">set_position(x, y) / set_scale(sx, sy)</span>

骨架整体平移 / 缩放（负值翻转）。

##### <span class="c-func">drain_animation_events() -> list[tuple]</span>

排空动画事件（apply 期触发——脚步/受击帧/音频提示的**反馈通道**）；
每条 `(name, time, int_value, float_value, string_value)`。每帧调用
一次，drain 即清（内部缓冲按步累积）。

##### <span class="c-func">render_commands() -> RenderCommands</span>

整帧渲染数据：命令只是**区间**，数据是四条 `Array`。

| 成员 | 说明 |
|---|---|
| `count()` | 命令条数 |
| `vertices()` | `Array[f32]`，每顶点 pos2+uv2 交错（直接 `ac.mesh(["float32x2","float32x2"], vertices=…)`） |
| `indices()` | `Array[u16]`（顶点数 >65535 时 u32），全帧，基址已并 |
| `ranges()` | `Array[u32]`，每条 5 项：`vertex_start`（交错 float 下标）/ `vertex_count` / `index_start` / `index_count` / `page` |
| `colors()` | `Array[f32]`，每条 4 项 rgba |
| `at(i)` | 第 i 条命令的**视图**（零拷贝切片）：`page` / `color` / `vertex_start` / `vertex_count` / `index_start` / `index_count` / `vertices` / `indices` |

批量画：整条流一次上传，按 `ranges` 切 draw；逐条画：`for i in range(c.count()): c.at(i)`。
两者同一份存储，不产生逐顶点 `PyFloat`。spineboy 18 条命令：整帧取一次
8.4 µs，全量 `at(i)` 55 µs（视图本身不复制数据）。

### <span class="c-class">Animation / AnimationState —— 播放状态机</span>

##### <span class="c-func">Animation.duration() -> float / name() -> str</span>

时长（秒）/ 名称。

#### <span class="c-func">AnimationState()</span>

状态机实例。

##### <span class="c-func">set_animation(anim, looping=True, time_scale=None)</span>

track 0 设当前动画。`time_scale` = 播放速度倍率（set 时可调——中途
调速待上游 track_mut；进度/速度的脚本侧精细化由 track_time 校准）。

##### <span class="c-func">queue_animation(anim, looping=True)</span>

track 0 排队下一动画（当前动画与已排队列播完后接续——**切换动画**
的队列形态）。

##### <span class="c-func">track_time(track=0) -> float | None</span>

轨道当前时间（秒——**播放进度**查询；空轨 None）。

##### <span class="c-func">clear_track(track=0) / clear()</span>

清指定轨道 / 清全部轨道（**停止动画**）。

##### <span class="c-func">update(dt)</span>

推进时间轴（帧循环调用；dt = 秒）。

##### <span class="c-func">apply(skeleton)</span>

姿态写进骨架（写后调 `update_world_transform()` 再查询/渲染）。

## <span class="c-func">渲染集成 —— gfxdraw.draw_spine</span>

#### <span class="c-func">pygame.gfxdraw.draw_spine(f, skeleton, pages, transform=None)</span>

spine 骨架渲染——`render()` 命令流内部直推会话 batch（渲染中心在
pygame；uv 翻 v，positions 为 spine 世界坐标直入中心系）。

- :param f: 渲染会话（`with screen.render() as f`）
- :param skeleton: 已 update_world_transform 的骨架
- :param pages: 图集页 Surface 表（`pages[cmd.page]` 索引；demo 的
  程序化 region = page0 单页）
- :param transform: 定位矩阵（CPU 烘进顶点；None = 恒等——**不收会话
  `set_transform` 的持久值**）
- 程序化数据源：`pygame_spine.demo_textured_skeleton()`（三骨链 +
  body/hand 两 region 方块 + default skin——零资产渲染链）。
  demo：`pygame-rs-dev/examples/spine_render_demo.py`
