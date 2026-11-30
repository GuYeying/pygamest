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

**格式轴**：默认只开常用轴（`minimal` + `fbx` + `dae`）。USD / SketchUp
/ Draco / 3MF 等要拉重依赖，`Cargo.toml` 里加 feature 后重编即可；没开
的格式解析会返回 `ValueError`（上游 `FeatureDisabled`）。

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
| `indices` | `list[int]` | u32 索引，多 primitive 已按顶点基址重编号拼接 |
| `prims` | `int` | 拼接了几个 primitive |
| `vertices` | `int` | 顶点数（= len(positions)//3） |

空场景（没有任何可画三角面）抛 ValueError。索引上限照旧是 u16——
超过 65535 顶点要自己分块（`VertexBuf.set_indices` 收 u16）。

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

`pygamest-dev/examples/pure_examples/pygame/modelparse/load.py`——四份真实
资产（两份 glTF、两份 COLLADA，单位分别是米 / 英寸 / 厘米）逐份解析并打印
全部接口点验，再归一化到同一尺幅用 `gfxdraw` 转起来；按键换模型 / 切线框
/ 停自转。控制台 `[modelparse]` 逐接口打点。
