# pygame_ozz

```{warning}
⚠️ **使用前必读**：本模块**编译默认不含**——feature `ozz` 门控且需
**nightly rustc**（上游 std::simd；wasm 需 simd128 target-feature）。
构建：`cargo +nightly build --features ozz`，否则
`import pygame_ozz` 即 ImportError。
```

3D 骨骼动画绑定——上游
[ozz-animation-rs](https://github.com/SlimeYummy/ozz-animation-rs)
（MPL-2.0，ozz-animation 的 Rust 移植），经 pygame_ozz 兄弟 crate 的
`Player` 会话（采样→局部→模型矩阵三段 job 薄封装）。**独立顶层 Python
模块**（`import pygame_ozz` 直达）。

```{note}
[工具链] 上游使用 std::simd——**需 nightly rustc 构建**。feature `ozz`
门控（不在 default——stable 默认构建不含本模块）；宿主侧
`cargo +nightly build --features ozz` 激活后 import 可用。

[数据流] `demo_player()` / `OzzPlayer(skeleton_path, animation_path)`
→ `sample(ratio)` → `model_matrices()`（每关节 16 f32 列主矩阵流，
**f32 Array 句柄**——引擎蒙皮 mesh draw 面落地后接 GPU；v1 数据出口）。
关节坐标同理走 `joint_positions_xy()`（Array）与 `joint_bounds_xy()`
（4 个数的包围盒）。

[测试链] `demo_player()` 内嵌 ozz playback 测试资产（零资产直构）。
```

## <span class="c-func">函数</span>

#### <span class="c-func">demo_player() -> OzzPlayer</span>

playback 测试资产直构（零资产测试链）。

#### <span class="c-func">player_from_bytes(skeleton_bytes, animation_bytes) -> OzzPlayer</span>

从**内存字节**建会话（`OzzPlayer` 那条要落盘的路径的免盘版）——配
`SkeletonBuilder` / `AnimationBuilder` 用，资产直接由数据现造：

```python
skel = sb.to_bytes()
anim = ab.to_bytes()
player = pygame_ozz.player_from_bytes(skel, anim)
```

## <span class="c-class">类</span>

### <span class="c-class">SkeletonBuilder —— 用数据造骨架</span>

上游 `ozz-animation-rs` 只有读侧（`Skeleton::from_archive`），没有 builder
/writer，所以本 crate 在 `build.rs` 里按读侧格式反推了写出器：写出来的
就是标准 `.ozz` 字节，`from_archive` 与 `player_from_bytes` 都认。

#### <span class="c-func">SkeletonBuilder()</span>

空骨架。

#### <span class="c-func">add_joint(name, parent, translation, rotation, scale)</span>

加一根骨。`parent` 传 -1 为根，**父必须在子之前加**（顺序就是骨号）；
`rotation` 是 `[x, y, z, w]` 单位四元数，`scale` 常传 `[1,1,1]`。
`pygame_modelparse.mesh()["bones"]` 的 `name/parent/t/r/s` 正好对位。

#### <span class="c-func">add_bones(bones)</span>

一次把 `mesh()["bones"]` 整批转成关节——等价于对每项调 `add_joint`，
但不用在 Python 里写循环：

```python
sb = pygame_ozz.SkeletonBuilder()
sb.add_bones(me["bones"])
```

每项要 `name/parent/t/r/s`，缺字段或父不在已有关节之内都会抛 ValueError。

#### <span class="c-func">count() -> int</span>

已加骨数。

#### <span class="c-func">to_bytes() -> bytes</span>

骨架资产。空骨架、父索引越界或骨过多抛 ValueError。

### <span class="c-class">AnimationBuilder —— 逐帧攒动画</span>

#### <span class="c-func">AnimationBuilder(name="")</span>

#### <span class="c-func">add_frame(time, locals)</span>

一帧：`time` 是秒（首帧请从 0 起），`locals` 是**全骨平铺的 10×骨数**
个数——每根骨 `t3 r4 s3`，骨序必须与骨架一致（`modelparse.bake()` 的
`locals` 切片直接喂）。`locals` 收 `render.Array`（f32）或 list，前者
不逐元素进 Python 堆。帧数、骨数在 `to_bytes()` 时才校验一致。

#### <span class="c-func">add_baked(baked)</span>

一次把 `modelparse.bake()` 的返回整批加进来（读 `times` + `locals`，
按帧数切好），等价于逐帧 `add_frame`：

```python
ab = pygame_ozz.AnimationBuilder(name)
ab.add_baked(m.bake(0, 24.0))
```

`locals` 长度对不上帧数、或骨数与前面几帧不一致都会抛 ValueError。

#### <span class="c-func">count() -> int</span> / <span class="c-func">duration() -> float</span>

已加帧数 / 最后一帧时间。

#### <span class="c-func">to_bytes() -> bytes</span>

动画资产。骨数前后不一致、帧时间不递增都会抛 ValueError。

写出时会替你做两件"数据整理"，都不改变每一帧的姿态：

- **时间点归一化**：ozz 的 `ratio`（0..1）是直接和存档里的 timepoints 比大
  小的（`sampling_job::key_ratio`），中间没有乘时长这一步，所以存档里的
  timepoints 必须是比例值。`add_frame()` 照旧收秒，归一化在写出时完成；
  `duration()` 与 `OzzPlayer.duration()` 仍是真实秒数。
- **四元数半球对齐**：ozz 的插值是 `nlerp`（纯 lerp + 归一，**没有最短路径
  判断**）。同一根骨相邻两帧若四元数反号（`dot < 0`，`q` 与 `-q` 是同一个
  旋转的两种写法），插值会走长弧、中途穿过近零长度再归一——姿态表现为
  "凭空拧一下"。写出时按骨逐帧翻符号，保证 `dot ≥ 0`。

> 注意：`modelparse.bake()` 的 `locals` **不保证**符号连续，反号是烘焙侧的
> 正常现象（四元数本身就有双覆盖）。要自己做插值的话，先按同样规则掰到同
> 一个半球，别直接对原始键做 lerp。

### <span class="c-class">OzzPlayer —— 采样会话</span>

#### <span class="c-func">OzzPlayer(skeleton_path, animation_path)</span>

从两个 .ozz 文件**路径**构建（skeleton.ozz + animation.ozz——ozz offline
工具导出）。路径进、对象出：读文件在绑定层闭环，Python 不碰字节。

##### <span class="c-func">num_joints() -> int</span>

关节数。

##### <span class="c-func">joint_names() -> list[str]</span>

关节名表（骨序）。

##### <span class="c-func">duration() -> float</span>

动画时长（秒）。

##### <span class="c-func">sample(ratio)</span>

采样动画（`ratio` 为 0..1 的归一化动画时间），重建全部关节的模型
矩阵——每帧绘制前调用一次：

```python
player.sample(t / player.duration())
```

**数据口速查**——下面几个口读的都是 `sample()` 留下的同一份缓存，按要的
东西挑一个（前四个都是句柄/少量数值，批量数据不逐元素进 Python）：

| 方法 | 返回 | 什么时候用 |
|---|---|---|
| `model_matrices()` | f32 `Array`（16×关节数） | 自己算投影/蒙皮，或按下标取单骨矩阵（`.tolist()`） |
| `model_matrices_padded(n)` | f32 `Array`（16×n，空槽补单位阵） | 直喂 `write_buffer` 当骨骼数组 |
| `joint_positions_xy()` | f32 `Array`（2×关节数，平铺 x,y） | 自己画骨骼线 / 做 2D 投影 |
| `joint_bounds_xy()` | `(minx, miny, maxx, maxy)` | 只要自适应缩放的包围盒 |
| `joint_parents()` / `joint_names()` | `list[int]` / `list[str]` | 连线拓扑 / 骨名表 |

##### <span class="c-func">model_matrices() -> render.Array</span>

返回模型矩阵流（每关节 16 个 f32，列主序——上一次 `sample()` 的
缓存）。f32 `Array`：21 骨就 336 个数一次拷贝，不产生 PyFloat
（实测 0.9 µs）；要按下标取骨矩阵就 `.tolist()` 一次——那一步 19.8 µs
（336 个 PyFloat，与原来每次返回 list 同级），省的是**不需要 list 的
那些调用**。

##### <span class="c-func">model_matrices_padded(max_bones) -> render.Array</span>

定长版：同上，但补齐到 `max_bones` 个矩阵，空槽是单位阵——着色器里
骨骼数组是定长写法（`array<mat4x4<f32>, N>`），这一份直接上传即可，
不用在脚本里拼单位阵：

```python
player.sample(ratio)
ac.write_buffer(bones_buf, player.model_matrices_padded(MAX_BONES))
```

返回的是 f32 `Array`（21 骨补到 32 槽 = 512 个数也只是一次拷贝，
**不产生 512 个 PyFloat**），`write_buffer()` 认它，不需要 `.tolist()`。
实测 cesium_man 补到 32 槽 1.2 µs/次（原来走 list 要 34 µs）。

骨数超过 `max_bones` 抛 `ValueError`（截断会静默画出错画面，不干）。

##### <span class="c-func">joint_positions_xy() -> render.Array</span>

返回全部关节的世界坐标（骨序同上）——**平铺 x,y**，长度 = 2×关节数，
f32 `Array`：自投影或自绘用。`tolist()` 之后就是
`[x0, y0, x1, y1, ...]`，第 i 个关节在 `[2i]` / `[2i+1]`。

只要包围盒就别走这个——用 `joint_bounds_xy()`：

##### <span class="c-func">joint_bounds_xy() -> tuple[float, float, float, float]</span>

关节 xy 包围盒 `(minx, miny, maxx, maxy)`，自适应缩放的调用方只要这
4 个数。未 `sample()` 时各骨都在原点，给 `(0, 0, 0, 0)`——请在
`sample()` 之后取。

```python
minx, miny, maxx, maxy = player.joint_bounds_xy()
scale = min(380.0 / max(1e-3, maxx - minx), 420.0 / max(1e-3, maxy - miny))
```

实测 67 骨：`joint_bounds_xy()` 0.5 µs；老路（`joint_positions_xy()` 拿
坐标再在 Python 扫 min/max）17 µs。

##### <span class="c-func">joint_parents() -> list[int]</span>

返回每个关节的父关节序号（根关节为 -1）——骨架拓扑遍历用。

## 渲染集成

`pygame.gfxdraw.draw_ozz_bones(f, player, scale=80.0, cx=0.0, cy=0.0,
transform=None)` 直接绘制骨架骨骼线（父子关节连线 × 缩放 + 中心偏移
+ 定位变换 kwarg——ozz 的 y 向上与引擎同构，零翻转；transform CPU 烘
进线段坐标，None = 恒等）——蒙皮网格落地前的可视化形态：

```python
while True:
    player.sample((pygame.time.get_ticks() % dur_ms) / dur_ms)
    with screen.render() as f:
        pygame.gfxdraw.draw_ozz_bones(f, player, scale=80.0, cx=0, cy=0)
    await pygame.tasks.yield_now()
```

数据口 `joint_positions_xy()`（Array）/ `joint_bounds_xy()`（包围盒）/
`joint_parents()`（拓扑）支持自投影与自绘；只要自动适配缩放就取包围盒，
不用搬坐标。完整演示：自动适配 + 骨骼线/骨盒切换见
`pygame-rs-dev/examples/pure_examples/animation/ozz/ozz.py`，最小绘制链见
`pygame-rs-dev/examples/test_examples/ozz_render_demo.py`。

