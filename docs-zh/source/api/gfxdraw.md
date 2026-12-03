# pygame.gfxdraw

形状生成器（`gen_*`）产出 GPU 侧几何（`VertexBuf`）→ `draw_batch`
一口入批——2D/3D 几何共用这一条通道：**参数自包含**（`transform` /
`color` / `wireframe` / `blend` kwargs，one-shot 语义统一——本次是
本次、下次是下次）。

```{note}
首参 `f` 是**渲染会话**（`with screen.render() as f` 的 `f`，
或 Surface 会话）。

[坐标域] **相机是 per-call 参数**：`camera=`（`pygame.render.
game_camera_ortho` / `game_camera_perspective` 的产物）。不传 = 像素
正交（中心原点、y 向上，按目标逻辑尺寸）——**所有目标同构**（Screen
会话 / Surface / MRT 一致）。旧的会话级 `screen.set_camera` /
`pygame.gfxdraw.set_camera` / `clear_camera` **已删除**（2026-12-03
状态机退役：隐藏会话状态会静默漂移，与 `set_transform` 退役同款）。
缺省像素正交下直接喂像素坐标即可；要 3D 透视就逐次传 `camera=cam`。

[坐标系] 像素正交（缺省或显式正交相机）：**中心原点、y 向上、+x 向右**
（`translate(0, +100)` 落在画面**上**半、`-100` 落下半——2026-11-27
帧缓冲目视实测）。

[拓扑随数据] 顶点流的图元解释**随数据走**：填充族生成器烤入
`triangles`、线族烤入 `lines`——无需手工声明；自定义流经
`buf.topology` 属性覆写（"triangles"/"lines"）。

[剔除随数据] **内外约定与 VertexBuf 强绑定**（2026-11-28 定约）：
闭实体生成器（`gen_cube` / `gen_box` / `gen_sphere` / `gen_cylinder` /
`gen_cone`）烤入 `buf.cull = "back"`（绕序一致外向，内视全剔实证）；
开薄面 / 2D 族恒 `"none"`（单面板天然双面，像素域剔除无意义）；
线拓扑无面忽略剔除。`buf.cull` 属性可读写（"none"/"back"）覆写约定；
`draw_batch` 的 `cull` kwarg **已退役**——传了即 `TypeError`。

[图元函数族退役] SDL_gfx 风格图元函数（`filled_circle` / `box` /
`line` / `rectangle` / `set_color` 等直接绘制口）已全部剔除——形状
统一走 `gen_*` 生成器 + `draw_batch` 统一口（数据面收敛，见下节）。

[旧口退役] 会话上的**图元便捷口**（`r.rect` / `r.circle` / `r.line`…）
与整张贴图 `blit` 已剔除——图元走本模块，贴图走 `draw_surface`。会话
仍留低层逃逸舱 `fill` / `quad` / `vertices` / `blit_area`。`mesh` 插座
口也已退役（2026-11-28）——带贴图几何/特效一律自建管线（见插座表下
注记）。

[混合/剔除] `blend` **逐次参数**（2026-11-27 per-call 参数化）：
`draw_batch(..., blend=...)` / `draw_surface(..., blend=...)`。取值
`alpha`（默认）/ `opaque`（别名 `none` / `noblend`）/ `premultiplied` /
`additive` / `multiply`。`cull` **随数据**（2026-11-28——`draw_batch`
无此 kwarg，经 `buf.cull`；`draw_surface` **恒不剔除**——quad 每次绘制
1-4 个，剔除收益趋零，kwarg 同日退役，传了即 `TypeError`；`front`
仅供自建管线）。模块级
`pygame.render.set_blend_mode` / `set_cull_mode` **已删除**
（2026-11-28）——调用即 `AttributeError`，不留引导桩。

[3D 单一通道] 3D 直调口（`cube` / `sphere` / `plane` / `cylinder` /
`cone` / `polygon3d`）**已全部删除**——3D 一律 `gen_*` → `draw_batch`
（闭实体自动烤入 `buf.cull="back"`），配合 `screen.render_depth()`
深度会话 + `camera=cam` 逐次传透视相机。
```

## <span class="c-func">draw_batch 统一口</span>

顶点批绘制统一口——**参数自包含**（2026-11-25 接口破坏定约：替代
sticky 三口 + push 组合，FFI N+1→1；2026-11-27 one-shot 统一——
transform/color/wireframe 本次是本次、下次是下次，各自独立）。

```python
screen = pygame.display.set_mode((800, 600))

with screen.render() as t:
    # 缺省像素正交（中心原点）——像素坐标直接给
    # 拓扑随数据：outline 生成器烤入 Lines、填充生成器烤入 Triangles
    pygame.gfxdraw.draw_batch(
        t, pygame.gfxdraw.gen_circle_outline(60),
        transform=pygame.math.mat4_translation(-200, 0, 0),
        color=(230, 90, 60, 255),
    )
    pygame.gfxdraw.draw_batch(
        t, pygame.gfxdraw.gen_circle(60),
        transform=pygame.math.mat4_translation(200, 0, 0),
        color=(90, 160, 255, 255),
        wireframe=True,                      # one-shot 仅本批
        blend="additive",                    # 混合逐次给
    )
    seg = pygame.gfxdraw.VertexBuf()
    seg.extend(seg_bytes)                # f32 LE 直拷（每点 12 字节）
    seg.topology = "lines"
    pygame.gfxdraw.draw_batch(t, seg)     # 默认色/无变换/像素正交
```

- `transform=None`：不设模型矩阵（恒等直通；显式矩阵 py 侧 CPU 烘——
  **会话持久变换已删除**（2026-11-28），`set_transform` /
  `reset_transform` 不存在，变换只有 per-call `transform=` 一条路）
- `color=None`：会话当前色，**默认引擎紫 `(128, 0, 128)`**——彩色场景
  务必逐个给色（否则一屏同色分不清结构）
- `wireframe=None`：沿用会话当前线框开关。三角网格开线框会按**去重边**
  转成线段（`gen_rect` = 4 边框 + 1 条对角线，不是 6 条重复边），
  首次构建惰性索引、之后复用
- `blend=None`：`alpha`（取值见页首 note）
- `camera=None`：像素正交（目标逻辑尺寸，中心原点 y 向上）；给
  `GameCamera` 即该相机投影（3D 透视就用这条）
- 剔除**不收 kwarg**——随 `buf.cull`（见页首[剔除随数据]）

`VertexBuf` 内部是**完整几何**（每顶点 `pos3 + uv2 + color4`，32 字节，
与 sprite 顶点逐位同构）。`transform=` / `color=` 仍在**上传前**
烘进顶点（CPU 烘焙，语义与旧版一致），烘好的结果按
(几何版本 × transform × color) 缓存在 GPU 侧——同一个 `VertexBuf`
反复画只建一次缓冲，每帧零重传。渲染走 starfish-gfx 的
`shape_pipeline`。

#### <span class="c-func">VertexBuf()</span>

几何容器（非裸位置流——每顶点自带 uv 与颜色槽位，灌入时 uv 记 `(0,0)`、
颜色记白）。`add_point(x, y)`（z=0）/ `add_point3(x, y, z)` 单点
追加；`add_points(flat)` 扁平一维数组批量追加（一次调用，Rust 内
解包）；`extend(data)` bytes 直拷（f32 LE 内存块，长度须为 12 的
倍数——`struct.pack` / `array` / numpy 产出零解包）；`set_indices(
indices)` 设置索引；`clear()` 清空复用容器。

**版本计数**：任何写操作（加点 / 设索引 / 改 `topology` / 改 `cull`）
让几何版本 +1，旧 GPU 变体自然失效、按需重建——改完再画即可，不用
手动 "upload"。

**`topology` 属性**（可读写）：`"triangles"`（默认）/ `"lines"`——
自定义流的图元解释覆写口。

**`cull` 属性**（可读写）：`"none"`（默认）/ `"back"`——内外约定
覆写口。闭实体 `gen_*` 烤入 `"back"`，自定义 3D 外向绕序流想启用
背面剔除就设它；`"front"` 与其他值拒绝（`ValueError`）。线拓扑忽略
剔除（无面可剔）。

**`shaded` 属性**（可读写）：`False`（默认，纯色）/ `True`（面法线
明暗）。3D 体生成器烤入 `True`，2D 族与线恒 `False`；手写流想要立体
感自己置 `True`（只对三角拓扑生效，机制见页末 3D 族约定）。

```python
buf = pygame.gfxdraw.VertexBuf()
buf.add_points([x1, y1, 0, x2, y2, 0, x3, y3, 0])   # 3 个点
buf.set_indices([0, 1, 2])
buf.topology = "lines"                               # 覆写解释（可选）
buf.cull = "back"                                    # 覆写内外约定（可选）
pygame.gfxdraw.draw_batch(t, buf)
```

#### <span class="c-func">draw_batch(f, data, transform=None, color=None, wireframe=None, blend=None)</span>

顶点批绘制。`data` 只收 `VertexBuf`（拓扑/索引/剔除约定随数据）——
外部数据先 `VertexBuf().extend(bytes)` / `add_points(flat)` 灌进去再
提交。`blend` 是**本次绘制的管线状态**（不落回会话，见页首 note）；
剔除走 `data.cull`（无 kwarg——传了即 `TypeError`）。

同一个 `VertexBuf` 可以在多帧、多处反复提交：几何不变、只换
`transform`/`color` 时各建一份 GPU 变体（上限 16 份，超出清空重建）；
完全相同的绘制参数直接复用已上传缓冲。

#### 生成器族（gen_*）

Rust 内生成几何（顶点已带 uv/颜色槽位），返回 `VertexBuf`——性能与
生成全程不落地 Python 一致。2D 形状产出为**原点中心局部坐标**
（`gen_line`/`gen_polygon`
系例外——输入点即局部坐标）。**拓扑烤入**：填充族 → `triangles`、
`*_outline`/`line`/`arc` → `lines`。**剔除烤入**：闭实体 →
`back`、开薄面 / 2D 族 → `none`：

| 生成器 | 产出 | 烤入拓扑 | 烤入剔除 |
|---|---|---|---|
| `gen_circle(radius, segments=48)` | 填充圆（扇形三角化） | triangles | none |
| `gen_circle_outline(radius, segments=64)` | 圆周线（1px） | lines | —（无面） |
| `gen_rect(w, h)` / `gen_rect_outline(w, h)` | 矩形 / 周界线 | triangles / lines | none / — |
| `gen_ellipse(rx, ry, segments=48)` | 填充椭圆 | triangles | none |
| `gen_arc(radius, start_deg, stop_deg, segments=48)` | 圆弧线（度数制） | lines | —（无面） |
| `gen_line(x1, y1, x2, y2)` | 线段 | lines | —（无面） |
| `gen_polygon(points)` / `gen_polygon_outline(points)` | 多边形填充 / 周界线 | triangles / lines | none / — |
| `gen_cube(size)` / `gen_box(min, max)` | 立方体 / 轴对齐盒（3D） | triangles | **back** |
| `gen_sphere(radius, su=16, sv=12)` | 球体（3D，**中心原点**） | triangles | **back** |
| `gen_plane(center, right, up, size)` | 任意朝向面片（3D） | triangles | none（单面板双面） |
| `gen_cylinder(radius, height, segments=24)` / `gen_cone(radius, height, segments=24)` | 圆柱 / 圆锥（3D，**原点 = 柱高中点**，沿 +y 挤出） | triangles | **back** |
| `gen_polygon3d(points)` | 3D 多边形板（Newell 稳健三角化） | triangles | none（单面板双面） |

**3D 族约定**（配合 `screen.render_depth()` + `camera=cam` 逐次传
透视相机，一律显式 `transform=` 摆位）：

- `gen_sphere` / `gen_cylinder` / `gen_cone` 以**自身原点为心**（柱/锥
  = 柱高中点），没有 `center` 参数——摆位靠 `transform=mat4_translation(...)`；
- 闭合体统一 **CCW 外向绕序**，烤入的 `back` 剔的是背向面（内容层
  按 Ccw = 正面裁决；内视全剔已探针实证）。单面板（`gen_plane` /
  `gen_polygon3d`）恒 `none` 双面可见——需要单面就 `buf.cull = "back"`；
- **已知边界**：负行列数变换（镜像 `mat4_scale(-1,1,1)` 等）翻转绕序，
  烤入的 back 会剔掉本应可见的面（静默隐形）——det<0 自动翻转剔除
  属后续批次，现版镜像场景请 `buf.cull = "none"` 或复制缓冲覆写；
- **面法线明暗默认开**（2026-12-02 起）：3D 体生成器（`gen_cube` /
  `gen_box` / `gen_sphere` / `gen_cylinder` / `gen_cone` / `gen_plane` /
  `gen_polygon3d`）烤入 `shaded = True`，按三角朝向打一盏固定主光
  ——立方体能看出顶/正/侧三档亮度，球/柱/锥有环绕明暗、棱边自然显形。
  顶点不带法线，法线由片元用视空间位置差分求得，所以是 **flat**：每个
  三角一色阶，三角交界有 1px 接缝（这是 flat 的固有特征，不是错缝）。
  **2D 族与线拓扑恒 `shaded = False`**，纯色直出、颜色与旧版逐像素
  一致；手写 `VertexBuf` 缺省也是 `False`，想要立体感置
  `buf.shaded = True` 即可（线框永远不打光）；
- 旧 3D 直调口（`cube(f, min, max)` / `sphere(f, center, r)` /
  `cylinder(f, base_center, r, h)` 等带绝对坐标的便捷口）**已删除**，
  文档/案例里再出现即过期写法。

## <span class="c-func">贴图通道（draw_surface）</span>

#### <span class="c-func">draw_surface(f, src, transform=None, src_rect=None, dst_rect=None, tint=None, alpha=None, blend=None, camera=None)</span>

画一张离屏面（单口——原 `draw_surface` / `draw_surface_uv` /
`draw_surface_tf` 三口已合并，后两个名字**不存在**）。

- **位置两选一**：`transform`（Mat4，**中心锚**——局部原点 = 面中心，
  可旋转/缩放/镜像）**或** `dst_rect=[x, y, w, h]`（轴对齐拉伸到该矩形；
  y 向上，`[x, y]` 是矩形左下角）。两者同给抛 `ValueError`；全不给 = 中心
  锚原尺寸直绘。
- `src_rect=[u0, v0, u1, v1]`：源面**归一化 UV** 子区域（不是像素）——
  精灵表/九宫格切片用它。
- `tint=(r, g, b, a)`：整体染色（乘算）；`None` = 原色直出。
- `alpha=0..255`：整体透明度（与 `tint` 的 a 分量相乘）。`alpha` 混合档下
  就是最终不透明度——只想淡入淡出时不必再借 `tint` 传一次白色。
- `blend`：同 `draw_batch`（逐次管线状态）。剔除恒 `none`（quad 每次
  绘制 1-4 个，剔除收益趋零——无 `cull` kwarg，传了即 `TypeError`）。
- `camera`：同 `draw_batch`（None = 像素正交）。3D 场景里贴 HUD/贴图
  面要么不传（像素域），要么传透视相机放在世界空间。

布局/着色/UV 的数值全在引擎侧 `DrawTarget::draw_surface_layout`
（starfish-pygame），绑定层只剩「互斥检查 + 取值范围检查 + 类型转换」——
同一套语义也能从 Rust 直接调，不经过 Python。

```python
pygame.gfxdraw.draw_surface(t, sprites, src_rect=(0.5, 0.0, 1.0, 0.5),
                            dst_rect=(100, 80, 64, 64))
pygame.gfxdraw.draw_surface(t, sheet,
                            transform=pygame.math.mat4_translation(0, 0, 0)
                            @ rot, tint=(255, 120, 120, 255))
pygame.gfxdraw.draw_surface(t, panel, dst_rect=(0, 0, 320, 64), alpha=128)
```

## <span class="c-func">动画与外接管线插座</span>

| 口 | 签名要点 | 几何/网格来源 |
|---|---|---|
| `draw_spine` | `draw_spine(f, skeleton, pages, transform=None, camera=None)`——spine 命令流 → 网格上屏 | `pygame_spine::mesh_commands`（命令 → 扁平顶点 + 定位矩阵烘焙） |
| `draw_ozz_quads` | `draw_ozz_quads(f, skel, pose, scale=1.0, cx=0.0, cy=0.0, size=14.0, transform=None, camera=None)`——ozz 关节盒体 | `pygame_ozz::render::joint_quads`（父子骨段定向 / 根方块 / 缩放居中） |
| `draw_ozz_bones` | `draw_ozz_bones(f, skel, pose, scale=1.0, cx=0.0, cy=0.0, transform=None, camera=None)`——骨架线（调试形态） | `pygame_ozz::render::joint_bones`（父子段端点 + 像素整数化） |

三个口在绑定层只做「取关节/骨骼世界位 → 调生成器 → 提交」，几何规则
（朝向、取整、uv 翻转、矩阵施加位置）都在各自适配 crate 里，Rust 侧
可直接复用同一份生成器。

**`mesh` 口已删除**（2026-11-28——能力是自建管线路线的严格真子集：2D
锁死、单一均匀色、状态不可控、零例案使用）。带贴图几何/特效/3D 网格
一律走**自建管线**（`render.access().mesh(...)` + `pipeline(...)`
+ raw pass——见 `render.md`）；引擎内部 `draw_mesh` 保留（spine/ozz
桥承重，不经 py 面）。

### 相机参数（camera=）

#### <span class="c-func">camera=None</span>

所有绘制 API（`draw_batch` / `draw_surface` / `draw_spine` /
`draw_ozz_quads` / `draw_ozz_bones`）的 `camera` kwarg：

- **不传 / `None`** = 像素正交（按目标逻辑尺寸，中心原点、y 向上）——
  MRT / Surface / Screen 三目标同构；
- **给 `GameCamera`** = 该相机投影（`mvp = camera.mvp() × transform`，
  transform 仍 CPU 烘焙进顶点）。

```python
cam = pygame.render.game_camera_perspective(55.0, 800, 600, 800, 600, 0.1, 100.0)
cam = cam.with_view(pygame.math.mat4_translation(0.0, -2.2, -8.0))

with screen.render_depth() as rt:
    rt.fill((12, 13, 22))
    pygame.gfxdraw.draw_batch(rt, box_buf, transform=spin, camera=cam)   # 3D
    pygame.gfxdraw.draw_surface(rt, hud, transform=pos)                 # 2D HUD（像素正交）
```

**会话级相机状态已退役**（2026-12-03）：`screen.set_camera` /
`pygame.gfxdraw.set_camera` / `clear_camera` 全部删除——调用即
`AttributeError`。相机是**值对象**，一次构造、多处显式传；同相机连续
绘制自动合并同段（`mvp` 值相同），换相机才切段，矩阵计算零额外成本。
