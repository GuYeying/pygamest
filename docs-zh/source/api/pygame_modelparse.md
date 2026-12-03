# pygame_modelparse

```{warning}
⚠️ **使用前必读**：本模块**编译默认不含**——feature `modelparse` 门控。
构建：`cargo build --features modelparse`（stable 可），否则
`import pygame_modelparse` 即 ImportError。
```

3D 模型解析绑定——上游
[polysmelt](https://crates.io/crates/polysmelt)（0.23.0，`MIT-0 AND MIT`）
——把 60+ 种模型格式读成**同一份 glTF 2.0 `Document`**（JSON + buffer
字节都在内存），再统一吐 GLB / 平面三角面数组。**独立顶层 Python
模块**（`import pygame_modelparse` 直达）。

```{note}
**模块分工**：本模块只解析、不渲染——三角面数组直接喂
`pygame.gfxdraw.VertexBuf`（位置流 + u16 索引）或
`pygame.render.access().mesh(...)`（自建管线）；物理与骨骼动画仍归
`pygame_physics` / `pygame_ozz` / `pygame_spine`。

**统一中枢**：不管源文件是 glTF、FBX、COLLADA 还是 OBJ，进来之后都是
一份 glTF 2.0——单位、上轴、左右手系已经归一（`source_info()` 里
`converted` 三标记说明上游替你转了什么），所以 Python 侧不需要为每种
格式写分支。

**格式轴**：默认只开常用轴（`minimal` + `fbx` + `dae`）。
`minimal` 已覆盖 STL / PLY / OBJ / 3DS / glTF / MMD / DXF / LWO / 一堆动作
捕捉与点云格式；`fbx` 与 `dae`（COLLADA）另开，这三轴基本能吃掉游戏与
DCC 交换里常见的资产。

剩下几个轴要不要开，看你的资产库里到底有什么：

| 轴 | 是什么 | 开了意味着 |
|---|---|---|
| `usd` | **Universal Scene Description**，Pixar 的影视级场景描述格式（`.usd` / `.usda` / `.usdc`），DCC 之间整场景（含层级、变体、分层引用）交换的事实标准 | 拉 `openusd` 依赖树，编译时间与产物体积明显上去；不做影视管线就没必要 |
| `draco` | Google 的网格压缩扩展 **KHR_draco_mesh_compression**，glTF 里把顶点流压成 Draco 段（移动端省 5–10 倍体积） | 只有**读带 Draco 压缩的 glTF** 才需要，解压由 `document.decode()` 兜；普通 glTF 用不上 |
| `3mf` / `skp` / `webp` | 3D 打印容器 / SketchUp 原生 / WebP 贴图 | 同上，按资产决定 |

没开的格式解析会返回 `ValueError`（上游 `FeatureDisabled`）。

**姿态**：`mesh()` 取**静态姿态**（`Pose::Rest`）——节点变换、实例、
morph、skin 全部烘平成一份三角面。想让它动起来，本模块另出一套骨骼数据：
`mesh()["bones"]`（骨架）、`mesh()["joints"]/["weights"]`（每顶点四路骨号
与权重）、`skins()`（逆绑定矩阵）、`animations()` + `bake()`
（动画按 fps 采样成每骨局部 TRS）。这套正好是 `pygame_ozz` 的输入形态——
`SkeletonBuilder` / `AnimationBuilder` 直接吃，采样出的骨世界矩阵再和
`skins()` 的逆绑定相乘就是蒙皮矩阵。完整链路见 `anim.py`。
```

## <span class="c-class">类</span>

### <span class="c-class">Model —— 已解析模型</span>

`Document` 薄壳。解析即完成（`load` / `load_bytes` 返回到手就能查）。

#### <span class="c-func">source_info() -> str</span>

文件自述——格式/版本、`meters_per_unit`、`unit`、`up_axis`、
`forward_axis`、`handedness`、`frame_rate`、作者/工具/时间/版权、
以及 `converted`（单位/上轴/手系是否被上游改过）。字段随格式差异很大，
故走**字符串**（上游 `SourceInfo` 的 Debug 面），不做逐字段绑定。调试与
资产审计读它。

#### <span class="c-func">format() -> str</span>

识别出的源格式名（`glTF` / `COLLADA` / `OBJ` / `STL` …），判不出回
`"unknown"`。

#### <span class="c-func">triangles() -> int</span>

默认场景三角面数（只数 JSON，不解码 buffer——查规模用）。

#### <span class="c-func">vertices() -> int</span>

展平后的顶点数（含展平开销，算一次）。

#### <span class="c-func">mesh(layout=None) -> dict</span>

静态姿态展平成一份三角面后的数组出口（**展平只做一遍**，两个参数都是
按需取）：

| 键 | 类型 | 说明 |
|---|---|---|
| `positions` | `Array` | 平铺 xyz（长度 = 顶点数×3），f32 句柄 |
| `normals` | `Array` | 平铺 xyz；源里没有则补 0 |
| `uvs` | `Array` | 平铺 uv；源里没有则补 0 |
| `colors` | `Array` | 平铺 **rgb**（顶点色，alpha 走材质）；源里没有则补 1 |
| `indices` | `Array` | u16 索引（>65535 顶点时 u32，看 .dtype），多 primitive 已按顶点基址重编号拼接 |
| `groups` | `list[dict]` | 每个 primitive 一条：`material`（材质号）、`index_start`、`index_count`、`vertex_start`、`vertex_count` |
| `prims` | `int` | 拼接了几个 primitive |
| `vertices` | `int` | 顶点数（= len(positions)//3） |
| `materials` | `int` | 材质数（= `len(materials())`，省一次调用） |
| `bones` | `list[dict]` | 骨架，详见下条；无骨架时空表 |
| `joints` | `Array` | 每顶点 4 个**骨骼号**（平铺，指向 `bones`，缺省补 0） |
| `weights` | `Array` | 每顶点 4 个权重（已归一，缺省补 0） |
| `bounds` | `dict` | 包围盒+包围球：`min`/`max`/`center`（各 3 个 float）、`radius`（到 `center` 的最大距离） |
| `vertex_bytes` | `list[bytes]` | **给 `layout` 时才有**：每分组一条交错顶点缓冲（见下） |
| `index_bytes` | `list[bytes]` | **给 `layout` 时才有**：每分组一条 u16 索引，基址已减（见下） |

`bounds` 是给「居中 + 缩放到镜头」用的：`center = (min+max)/2`，
`radius = max|v − center|`，和调用方自己扫一遍顶点算出来的完全一致，
只是这一遍已经在解析器里跑完了（`mesh()` 本来就遍历了全部顶点）。

七条属性都是 `pygame.render.Array` 句柄：数据在 Rust 里，py 侧只是一个
指针 + 长度 + dtype，**不再逐元素造 `PyFloat`**（cesium_man 3273 顶点：
22.97 ms → 2.21 ms）。要逐元素改/读才 `arr.tolist()`，那一步才付解释器堆
的代价；只读几个值用 `arr.at(i)` / `arr.slice(start, count)`。

这七条是**分属性平铺**的。喂 GPU 别在 Python 里拼交错数组，用下表里
`layout` 给出的 `vertex_bytes` / `index_bytes`（Rust 里已经按属性顺序重排
好、索引基址已减），`ac.mesh(layout, vertices_bytes=..., index_bytes=...)`
直接吃。

`bones` 每项：

| 键 | 类型 | 说明 |
|---|---|---|
| `name` | `str` | 骨骼名（节点名） |
| `parent` | `int` | 父骨**骨骼号**，根骨 -1；保证父在子之前 |
| `node` | `int` | 原文档里的节点号（`json()` 里对得上） |
| `t` | `list[float]` | rest 局部平移 xyz（父骨空间） |
| `r` | `list[float]` | rest 局部旋转四元数 **xyzw** |
| `s` | `list[float]` | rest 局部缩放 xyz |
| `world` | `list[float]` | rest **骨世界矩阵**（16 个 f32，列主序）——它的逆就是逆绑定 |

`t/r/s` 是**局部**值：把骨世界矩阵乘上父骨世界矩阵的逆再拆出来的。
`pygame_ozz.SkeletonBuilder.add_bones(bones)` 一次就能吃整张表；
要自己校验蒙皮空间的话，`world` 和 `skins()[0]["inverse_bind_all"]` 相乘
大概是单位阵（这是绑定姿态的定义，也让调用方不用自己乘父子链求逆）。

`joints` / `weights` 是**逐顶点**的，长度都是 `vertices * 4`——正好对应
着色器里的两个 `float32x4` 顶点属性。注意 glTF 源文件里的 JOINTS_0 是
“skin 槽号”，这里已经换算成骨骼号，所以可以直接拿去索引 `bones`。

`groups` 是**分材质绘制**的关键：一个模型常被拆成多个 primitive，各自
绑不同材质（box_animated 就是外蓝内紫两个），所以按 group 切顶点区间、
组内把索引减 `vertex_start` 重编号，才能各建一份 mesh 各配一套材质
参数——`render.py` 就是这么做的。

空场景（没有任何可画三角面）抛 ValueError。索引上限照旧是 u16——
超过 65535 顶点要自己分块（`VertexBuf.set_indices` 收 u16）。

#### <span class="c-func">layout=[…] —— 直出 GPU 字节</span>

给了 `layout`，返回值里会多两条 `list[bytes]`：`vertex_bytes`（每分组一条
**交错**顶点缓冲，小端 f32）和 `index_bytes`（每分组一条 **u16 索引，
基址已减**）。都是 `ac.mesh` 直接吃得下的形态：

```python
LAYOUT = ["float32x3", "float32x3", "float32x2", "float32x3",
          "float32x4", "float32x4"]                  # wgpu 顶点格式
ATTRS = ["position", "normal", "uv", "color", "joints", "weights"]

me = m.mesh(layout=ATTRS)              # 一次展平，全拿到
mesh = ac.mesh(LAYOUT, vertices_bytes=me["vertex_bytes"][0],
               index_bytes=me["index_bytes"][0])
```

`layout` 是属性名列表，**顺序即字节顺序**，可取 `position`(3f) /
`normal`(3f) / `uv`(2f) / `color`(3f) / `joints`(4f) / `weights`(4f)；
没写进 `layout` 的不占位，缺省的按上面的规则补（法线/uv/关节补 0，
颜色补 1）。两条列表都与 `groups` **一一对应**（一个 primitive 一条，
已按 `vertex_start/vertex_count` 裁好、索引也减过基址），所以
`vertex_bytes[i]` / `index_bytes[i]` 直接配 `groups[i]`，调用方既不用
`i - vertex_start` 也不用 `to_bytes + join`。

这是给「要渲染」的调用方省事的：交错本来只能在 Python 里逐顶点切片拼
（cesium_man 3273 顶点 32 ms），现在整条通路（展平 + 合并 + 交错 + 索引）
1.2 ms 就完了。某个分组超过 65535 顶点会抛 ValueError（u16 装不下），
该分组得自己分块。

#### <span class="c-func">skins() -> list[dict]</span>

蒙皮表（一副模型通常一条）：

| 键 | 类型 | 说明 |
|---|---|---|
| `name` | `str` | 蒙皮名（常为空） |
| `joints` | `list[int]` | 参与蒙皮的**骨骼号**，顺序与 `inverse_bind` 对齐 |
| `inverse_bind` | `list[float]` | 平铺逆绑定矩阵（每关节 16 个 f32，**列主序**），长度 = `len(joints)×16` |
| `inverse_bind_all` | `list[float]` | **全骨**逆绑定（16×`len(bones)`，按骨骼号索引）：skin 里的用左边那份，没进 skin 的按 rest 骨世界矩阵的逆补齐 |
| `bind_space` | `list[float]` | 网格节点在静止姿态下的世界矩阵（16 个 f32，**列主序**） |

逆绑定矩阵就是「把顶点从模型空间搬进骨空间」的那一步：蒙皮矩阵 =
`骨世界矩阵 × inverse_bind`。

`inverse_bind` **已经右乘过 `bind_space⁻¹`**。顶点是展平成场景空间的
（网格节点及其祖先的变换已经烘进 `vertices`），而 glTF 原文的逆绑定是
网格节点局部空间的，两者差一个 `bind_space`（等价于 three.js 的
`bindMatrixInverse`）。本模块把这个差折进返回值，所以：

- `骨世界矩阵 × inverse_bind` 可以直接作用在 `mesh()` 的 `vertices` 上；
- 静止姿态下它恒为**单位阵**，动画一动不会带进固定旋转。

`bind_space` 单独留一个键是给摆设用的：蒙皮结果落在场景空间，若相机是
Y-up 而资产根节点带了转向（cesium_man 的根节点矩阵就是 Y-up→−Z），
摆放时用 `bind_space⁻¹` 把场景摆正即可。

`joints` **可以少于** `bones` 总数——glTF 的 skin 只列真正被蒙皮的关节
（cesium_man 21 骨里只有 19 根在 skin 里，rigged_simple 是 4 骨里的 2 根）。
蒙皮着色器是按**骨骼号**取矩阵的，缺一根就会落到单位阵上把顶点钉死，
所以另给一条 `inverse_bind_all`：全骨、按骨骼号索引，skin 里那几根用文件
里的（已校正），其余按 rest 骨世界矩阵的逆补。案例里不需要再自己写矩阵
求逆（`anim.py` 之前那段 `inv_rigid` + 父子链相乘已经删掉）。

```{note}
**历史坑（0.3.10x 之前）**：早期版本直接把 glTF 原文的 `inverse_bind`
吐出来，于是 rest 姿态下 `rest_world × ibm` 恒等于 `bind_space` 而不是
单位阵。这个错位在绑定姿态完全看不出来（所有骨同一个固定旋转），
一旦动画转动某根骨就会把顶点绕错轴拧走，表现为「整条手臂糊成一片」。
现在折进返回值后不需要任何额外校正；案例里那条
`绑定姿态自检 骨世界×逆绑定 与单位阵最大偏差` 就是守这个不变量的。
```

#### <span class="c-func">animations() -> list[dict]</span>

动画表：每项 `{"name": str, "duration": float, "channels": int,
"frame_rate": float}`。`duration` 是秒（首尾时间点之差）；`channels` 是
通道数（一个节点的一条平移/旋转/缩放就是一个通道）；`frame_rate` 源文件
没写就是 **-1**，`bake()` 用的采样率自己定。

#### <span class="c-func">bake(animation=-1, fps=30.0) -> dict</span>

把动画按 `fps` 采样成**每骨局部 TRS**——也就是 `pygame_ozz` 动画的形态：

| 键 | 类型 | 说明 |
|---|---|---|
| `times` | `render.Array`（f32） | 每帧时间（秒），**已经归零**（首帧 t0 减掉了） |
| `locals` | `render.Array`（f32） | 平铺：每帧每骨 10 个数 `t3 r4 s3`，骨序同 `bones` |
| `bones` | `int` | 骨数 |
| `frames` | `int` | 帧数（= duration×fps 四舍五入 + 1） |
| `duration` | `float` | 动画时长（秒） |

`times` / `locals` 是 `render.Array`（Rust 侧持有，见
[render.Array](render.md#array)）：`add_baked()` 直读，不进 Python 堆；
要在 Python 里按帧切片就算 `.tolist()` 一次（49 帧 21 骨 = 10290 个数，
`bake()` 整体 1.1 ms，`.tolist()` 只在真需要逐元素时才付）。

`animation=-1` 只取一帧静止姿态（`frames=1`）。`fps` 缺省 30——
采样率越高越贴原曲线、字节越多，24 帧/秒够用。

```{note}
`times` 归零是**必须**的：动画首帧常常不在 t=0（rigged_simple 首帧在
0.0417），时间轴不归零的话 ozz 在 `ratio=0` 处会往第一帧之前回退，
采样直接 index out of bounds。
```

```{note}
`locals` 里的四元数是**原样输出**，相邻帧可能反号（`q` 与 `-q` 是同一个
旋转的两种写法，cesium_man 就有 8 处，最坏 `dot=-0.997`）。直接拿来做
插值会绕长弧。丢给 `pygame_ozz.AnimationBuilder` 不用管——写出时会自动
做半球对齐；自己在 Python 里插值则要先按 `dot < 0 就整体取反` 掰一遍。
```


#### <span class="c-func">materials() -> list[dict]</span>

材质表，按 `groups[i]["material"]` 取号。glTF 的 **金属-粗糙度**参数
模型，每项：

| 键 | 类型 | 说明 |
|---|---|---|
| `name` | `str` | 材质名 |
| `color` | `list[float]` | 基色 RGBA，**线性值**（不是 sRGB，直接进着色器） |
| `metallic` | `float` | 金属度 0–1 |
| `roughness` | `float` | 粗糙度 0–1 |
| `double_sided` | `bool` | 双面材质——该组管线 `cull="none"` |
| `alpha_cutoff` | `float` | 透明裁剪阈值；**-1 表示没有**（正常不透明） |
| `unlit` | `bool` | 无光照材质，按原色直出 |
| `emissive` | `list[float]` | 自发光 rgb |
| `color_image` | `int` | 基色贴图号（指向 `images()`），**-1 表示无** |
| `normal_image` | `int` | 法线贴图号，-1 无 |
| `metallic_roughness_image` | `int` | 金属-粗糙度贴图号，-1 无 |
| `occlusion_image` | `int` | AO 贴图号，-1 无 |

#### <span class="c-func">images() -> list[dict]</span>

内嵌贴图原字节：每项 `{"mime": str, "data": bytes}`（`image/png` /
`image/jpeg`）。直接
`pygame.image.load_from_bytes(img["data"])` 就是可用纹理，不需要落盘。
只含**已内嵌**的贴图——外部引用的图片文件由 `load()` 时的 Folder 资产源
去磁盘找，同样会进这张表。

#### <span class="c-func">glb() -> bytes</span>

整份文档按 GLB 打包（buffer 全进二进制 chunk）。换格式缓存、发给别的
运行时都走这条。

#### <span class="c-func">save_glb(path) -> int</span>

GLB 落盘，返回字节数。

#### <span class="c-func">json() -> str</span>

glTF 2.0 JSON 原文（buffer 无 `uri`——字节在文档里）。查材质、节点树、
动画轨、扩展时读它，配 `serde_json` 语义自己解。

## 模块函数

#### <span class="c-func">load(path) -> Model</span>

按扩展名（认不出再看文件头）识别格式；模型引用的 `.bin` / 纹理 /
MTL 按**所在目录**找（Folder 资产源）。解析失败抛 ValueError。

#### <span class="c-func">load_bytes(data, name="") -> Model</span>

内存解析——格式按 `name` 的扩展名（大小写无关）或 `data` 文件头判断；
`name` 可为空。该形态**不能引用外部文件**（要引用就用 `load`）。

```python
m = pygame_modelparse.load("assets/3dmodels/collada/seymour.dae")
print(m.format(), m.triangles(), m.vertices())
mesh = m.mesh()
buf = pygame.gfxdraw.VertexBuf()
buf.add_points(mesh["positions"])
buf.set_indices(mesh["indices"][:65535])   # u16 上限，大模型自己分块
```

## 样例

三个案例在 `pygamest-dev/examples/pure_examples/pygame/modelparse/`：

**`load.py` —— 只验解析**。四份真实资产（两份 glTF、两份 COLLADA，单位
分别米 / 英寸 / 厘米）逐份解析并打印全部接口点验，再归一化到同一尺幅用
`pygame.gfxdraw.VertexBuf` 转起来；按键换模型 / 切线框 / 停自转。控制台
`[modelparse]` 逐接口打点——想确认「这个格式能不能读」就看它。

**`render.py` —— 自建管线的通用着色器**。走
`pygame.render.access()` 那套自定义管线（对照
`examples/pure_examples/pygame/render/custom_render_pipeline.py`），把三份
不同材质形态的模型渲染成真颜色：

```python
m = pygame_modelparse.load(path)
me, mats, imgs = m.mesh(), m.materials(), m.images()
texs = [pygame.image.load_from_bytes(i["data"]) for i in imgs]

for g in me["groups"]:                      # 一个 primitive 一组的绘制
    mat = mats[g["material"]]
    v0, vn = g["vertex_start"], g["vertex_count"]
    i0, ic = g["index_start"], g["index_count"]
    verts = []                              # 交错布局：pos3 nrm3 uv2 col3
    for v in range(v0, v0 + vn):
        b = v * 3
        verts += me["positions"][b:b + 3] + me["normals"][b:b + 3]
        verts += me["uvs"][v * 2:v * 2 + 2] + me["colors"][b:b + 3]
    idx = [i - v0 for i in me["indices"][i0:i0 + ic]]   # 组内重编号
    mesh = ac.mesh(["float32x3", "float32x3", "float32x2", "float32x3"],
                   verts, index_bytes=b"".join(i.to_bytes(2, "little") for i in idx))
    tex = texs[mat["color_image"]] if mat["color_image"] >= 0 else dummy
    ...
```

着色器覆盖的分支（这就是「通用」的意思）：

- **颜色纹理**：`textureSample` × 材质基色——cesium_man 的内嵌 JPEG
- **材质参数**：`metallic` / `roughness` 进 Blinn-Phong（粗糙度压高光宽度、
  金属度抬反射基线）——box_animated 的蓝 / 紫两材质
- **顶点色**：`colors` 与基色相乘，源里没顶点色就是 1（不影响）
- **双面材质**：`double_sided` → `cull="none"`——seymour 的 4 个双面组
- **alpha cutoff**：`alpha_cutoff >= 0` 时 `discard` 半透像素（本批资产都没用到，
  代码路径留着）
- **色彩空间**：glTF 因子是线性的，输出前 `pow(c, 0.4545)` 转 sRGB 与贴图
  同域——不转的话纯色材质整体偏暗

两个坑写在案例注释里，抄的时候注意：`quat_from_axis_angle` 收**角度**（度）；
3D 走 raw 管线自管相机，gfxdraw 只负责 HUD——HUD 不传 `camera` 即像素
正交，不必再 `clear_camera`（会话级相机 2026-12-03 已删除）。

按键 1-3 换模型、R 自转、T 贴图开关、ESC 退出；也可以
`python render.py 1 0.78 still` 直接固定模型号 / 起始角 / 关自转，方便截图回归。

**`anim.py` —— 骨骼动画（modelparse + ozz + GPU 蒙皮）**。这是"日常写法"
的版本：两个函数（`open_model()` + `main()`），没有一行自检。三段链路：

```python
m = pygame_modelparse.load(path)
# 一次展平：元数据 + 两组现成字节（顶点交错 / u16 索引）
me = m.mesh(layout=["position", "normal", "uv", "color",
                                  "joints", "weights"])
skins = m.skins()

# ① 骨数据 → ozz 资产：两边都是整批调用，不写循环
sb = pygame_ozz.SkeletonBuilder()
sb.add_bones(me["bones"])
baked = m.bake(0, 24.0)                       # 动画按 24 帧采样成每骨局部 TRS
ab = pygame_ozz.AnimationBuilder(m.animations()[0]["name"])
ab.add_baked(baked)
skel = pygame_ozz.Skeleton.from_bytes(sb.to_bytes())
clip = pygame_ozz.Clip.from_bytes(ab.to_bytes(), skel, True)
sampler = clip.sampler()

# ② 顶点/索引直接喂（pos3 nrm3 uv2 col3 joints4 weights4）
mesh = ac.mesh(LAYOUT, vertices_bytes=me["vertex_bytes"][0],
               index_bytes=me["index_bytes"][0])

# ③ 逆绑定拿全骨那一份，直接按骨骼号索引——不需要任何矩阵求逆
ibm = skins[0]["inverse_bind_all"]

# ④ 每帧：ozz 采样 → 上传骨世界矩阵；逆绑定与居中参数只在建组时算一次
pose = sampler.pose(sampler.phase_at(t))
ac.write_buffer(bones_buf, skel.model_matrices_padded(pose, MAX_BONES))  # 补到固定长度
```

居中 + 缩放直接用 `me["bounds"]`：`center` 平移到原点、
`1.6 / radius` 缩到球半径 1.6，都放进**模型矩阵**（蒙皮之后），顶点本身
保持原始尺度。

顶点着色器做线性混合蒙皮（四路骨矩阵按权重加权，权重和归一）：

```wgsl
let m = bones[j] * ibm[j];                    // 骨世界 × 逆绑定
skinned = skinned + (m * vec4<f32>(v.pos, 1.0)).xyz * w;
```

界面只有一行：模型名 / 骨数 / 进度 / 暂停。按键：空格暂停、R 重播、
ESC 退出；`python anim.py 0.35 still` 是起始进度 / 定格，方便截图。

**`test/anim_selftest.py` —— 同一案例的自检版**。画面一样，但带仪表盘：
两份资产（cesium_man / rigged_simple，按键 1-2 换）、四行 HUD，控制台打三行
自检——`ozz 采样出的骨世界位置 vs 用 bake 的局部 TRS 手乘一遍`（差值只来自
16 位量化，实测 1.5e-4 / 1.1e-3）、`绑定姿态自检 骨世界×逆绑定 与单位阵最大
偏差`（`bones[j]["world"]` × `inverse_bind_all[j]`，应为 0）、`逆绑定有几根
来自 skin`。截图回归用它：`python test/anim_selftest.py 0 0.5 still`
（模型号 / 进度 / 定格）。

**`check_interp.py` —— 插值自检**。关键帧上逐位吻合，不代表关键帧之间也
对；ozz 的采样是 `nlerp` + timepoints 查找，错一处整段就飘。这个脚本把
`bake(0, 600)` 的密集采样当真值，对 41 个比例逐骨比位置和旋转：

```
[cesium_man]
  关键帧：骨=21 帧=49 时长=2.0000s 反号键=8 最小 dot=-0.9973
  插值误差：位置 0.00029（ratio=0.90）  旋转 0.09°（ratio=0.65）
  结论：通过
```

位置 < 0.005、旋转 < 1° 就是只剩量化噪声；出现几十度说明插值链路有问题，
先查 timepoints 有没有归一化、同骨相邻键的四元数有没有反号。


