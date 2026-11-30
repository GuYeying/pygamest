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
morph、skin 全部烘平成一份三角面。要播动画就走 `pygame_ozz` 那条
（ozz 吃 .ozz 骨骼动画），本模块不做动画求值。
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

#### <span class="c-func">mesh() -> dict</span>

静态姿态展平成一份三角面后的数组出口：

| 键 | 类型 | 说明 |
|---|---|---|
| `positions` | `list[float]` | 平铺 xyz（长度 = 顶点数×3） |
| `normals` | `list[float]` | 平铺 xyz；源里没有则补 0 |
| `uvs` | `list[float]` | 平铺 uv；源里没有则补 0 |
| `colors` | `list[float]` | 平铺 **rgb**（顶点色，alpha 走材质）；源里没有则补 1 |
| `indices` | `list[int]` | u32 索引，多 primitive 已按顶点基址重编号拼接 |
| `groups` | `list[dict]` | 每个 primitive 一条：`material`（材质号）、`index_start`、`index_count`、`vertex_start`、`vertex_count` |
| `prims` | `int` | 拼接了几个 primitive |
| `vertices` | `int` | 顶点数（= len(positions)//3） |
| `materials` | `int` | 材质数（= `len(materials())`，省一次调用） |

`groups` 是**分材质绘制**的关键：一个模型常被拆成多个 primitive，各自
绑不同材质（box_animated 就是外蓝内紫两个），所以按 group 切顶点区间、
组内把索引减 `vertex_start` 重编号，才能各建一份 mesh 各配一套材质
参数——`render.py` 就是这么做的。

空场景（没有任何可画三角面）抛 ValueError。索引上限照旧是 u16——
超过 65535 顶点要自己分块（`VertexBuf.set_indices` 收 u16）。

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

两个案例在 `pygamest-dev/examples/pure_examples/pygame/modelparse/`：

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
会话级 `set_camera` 会让 2D 层也走 3D 投影，画 HUD 前必须
`pygame.gfxdraw.clear_camera(rt)`。

按键 1-3 换模型、R 自转、T 贴图开关、ESC 退出；也可以
`python render.py 1 0.78 still` 直接固定模型号 / 起始角 / 关自转，方便截图回归。
