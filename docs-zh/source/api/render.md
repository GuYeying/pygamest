# pygame.render

底层渲染模块——用 WGSL 编写自定义渲染管线，配合 `raw_render()` 直绘
会话与计算会话使用。

渲染会话（`with screen.render() as f:` 的会话对象）是**纯通道**——
本身不承载绘制方法。绘制接口按内容分模块：图形图元与贴图用
[pygame.gfxdraw](gfxdraw.md)，文字用 [pygame.font](font.md)，自定义
管线命令用本模块的直绘会话。

## 坐标系与相机

- **中心原点、y 轴向上**——正交相机的视野为
  `(-w/2, -h/2) .. (w/2, h/2)`，与 3D 透视相机、物理米制系三方同构；
  鼠标 / 触摸 / 事件坐标由引擎统一换算到中心系
- 一切图元的位置 = `相机.mvp() × transform`——相机构造用
  [game_camera_ortho / game_camera_perspective](#gamecamera-正交与透视相机)，
  作为**逐次绘制的 `camera=` 参数**传入 [pygame.gfxdraw](gfxdraw.md)
- 不传 `camera` 时 = 像素正交（按目标逻辑尺寸，中心原点 y 向上），
  像素坐标直接可用；**会话级 `screen.set_camera` 已于 2026-12-03 删除**
- 自建管线（`raw_render`）**引擎不做相机兜底**——相机 buffer 由脚本
  全权管理（同帧多个 raw 会话须各持独立 buffer）

## 示例

```python
import pygame

ac = pygame.render.access()
cam_buf = ac.buffer(64)
vert_shader = ac.shader(WGSL_VERT)
mesh = ac.mesh(["float32x3"], tri_verts)

with screen.raw_render(depth=True) as p:
    p.set_pipeline(tri_pipe)
    p.set_bind_group(0, tri_bind)
    p.draw_mesh(tri_mesh)
```

wgpu 裸对象（Device / Queue / Buffer / TextureView）不出 Python 界——
一切经本模块句柄类安全收参。

## <span class="c-func">函数</span>

#### <span class="c-func">game_camera_ortho(lw, lh, pw, ph) -> GameCamera</span>

2D 正交 GameCamera（逻辑画布为视野域：`mvp = projection × view`，
世界 → 画布 NDC）。**画布 → 物理视口的 letterbox 不在这里**——由
`present_fit` 独立结算，绘制时引擎统一左乘（`present_fit × mvp`），
两段各管一程、不会互相施压。

- :param lw: 逻辑画布宽
- :param lh: 逻辑画布高
- :param pw: 物理视口宽（仅用于坐标映射/裁剪换算，不进 MVP）
- :param ph: 物理视口高（同上）
- :rtype: GameCamera

⚠️ **全屏案例须用实测值声明**：`set_mode((800,600), FULLSCREEN)` 的
800×600 是请求语义——全屏下引擎把逻辑画布回填为显示器物理分辨率，
`screen.get_size()` 返回的才是实际值。相机参数沿用请求值会和鼠标
坐标域脱钩（症状：指针标记在屏幕中心准确、离中心越远偏移越大）。
正确写法：

```python
screen = pygame.display.set_mode((800, 600), pygame.display.FULLSCREEN)
lw, lh = screen.get_size()
cam = pygame.render.game_camera_ortho(lw, lh, lw, lh)   # 逐次绘制传 camera=cam
```

#### <span class="c-func">game_camera_perspective(fov_deg, lw, lh, pw, ph, near, far) -> GameCamera</span>

3D 透视 GameCamera（fov 度数制；纵横比按**逻辑画布**；letterbox
同样不在相机——见上）。

- :rtype: GameCamera

#### <span class="c-func">present_fit() -> Mat4</span>

返回**画布 → 物理视口**的 letterbox 拟合矩阵（NDC 域）。桌面与全屏
下为恒等矩阵；Android 等窗口化平台上，会把自绘内容收进居中画布。

与相机矩阵的组合公式：`present_fit().mul_mat4(cam.mvp())`——相机
负责世界 → 画布，本矩阵负责画布 → 物理视口。

- :rtype: Mat4

#### <span class="c-func">set_blend_mode(mode) —— 已删除</span>

**已删除**（2026-11-27 per-call 参数化；2026-11-28 引导桩退役——调用
即 `AttributeError`）——混合改为**逐次绘制的参数**：

```python
pygame.gfxdraw.draw_batch(t, buf, blend="additive")
pygame.gfxdraw.draw_surface(t, surf, blend="premultiplied")
```

`blend=` 取值（大小写敏感）：

| 值 | 别名 | 行为 |
|---|---|---|
| `"alpha"` | `"blend"` | 常规半透明（默认） |
| `"opaque"` | `"none"` / `"noblend"` / `"no_blend"` | 不混合，直接覆盖 |
| `"premultiplied"` | `"premult"` | 预乘 alpha |
| `"additive"` | `"add"` | 加色 |
| `"multiply"` | `"mul"` | 正片叠底 |

#### <span class="c-func">set_cull_mode(mode) —— 已删除</span>

**已删除**（同日引导桩退役——调用即 `AttributeError`）——剔除随数据：
`buf.cull` 属性（`"none"` 默认 / `"back"`，闭实体 `gen_*` 已自动烤入
`back`）；`draw_surface` 恒不剔除（quad 收益趋零，无此 kwarg）。只保留
朝相机的面。内容层按 **Ccw = 正面**裁决（画面 y 向上 + CCW 外向几何，
2026-11-27 双三角像素实证），所以 `back` 剔的确实是背向面；`"front"`
仅供自建管线。

#### <span class="c-func">access(offscreen=False) -> ResourceAccess</span>

底层资源入口（自建管线建造工厂；须 `set_mode` 后，否则 RuntimeError）。

主屏 access 的默认颜色格式 = 交换链格式（平台相关：Web / macOS
Bgra8，Windows Rgba8）；`offscreen=True` 离屏版恒 Rgba8。

- :rtype: ResourceAccess

#### <span class="c-func">screen_size() -> tuple[int, int]</span>

主屏物理像素。

- :rtype: tuple[int, int]

#### <span class="c-func">screen_format() -> str</span>

主屏颜色格式名（wgpu 枚举字符串形态）。

- :rtype: str

#### <span class="c-func">screen_samples() -> int</span>

MSAA 样本数。

- :rtype: int

#### <span class="c-func">screen_attachment() -> ColorAttachment | None</span>

当前帧颜色附件（快照句柄；**须在帧内调用——present 后失效**）。

- :rtype: ColorAttachment | None

#### <span class="c-func">write_camera_mvp(buf, cam_mvp=None)</span>

把相机矩阵（列主 16 float）写入 Buffer——自建管线的相机传递口
（`group0/b0` 64B mat4 布局）。两种形态：

- **双参** `write_camera_mvp(buf, cam.mvp())` —— 传入自管相机矩阵，
  引擎自动左乘呈现拟合（letterbox）收进画布，脚本无需关心窗口缩放
- **单参** `write_camera_mvp(buf)` —— 写入全局相机 MVP
  （`present_fit × 屏上相机`），与段级绘制 / debug / egui 消费同一
  组合

#### <span class="c-func">screen_frame_state() -> str</span>

帧生命周期状态（诊断——定位探针时序与跳帧）。

- :rtype: str

#### <span class="c-func">set_fb_dump(on)</span>

帧缓冲取证 dump 开关（诊断；Android 落 dev_log）。

#### <span class="c-func">screen_probe() -> list</span>

帧缓冲网格回读（**诊断专用**；flip 前调用有效）——
`[(x, y, r, g, b, a), ...]`。

- :rtype: list

## <span class="c-class">类</span>

(gamecamera-正交与透视相机)=
### <span class="c-class">GameCamera —— letterbox 内聚相机</span>

**显式传入，杜绝兜底**（2026-11 定约，2026-12-03 收紧为 per-call）——
作为绘制 API 的 `camera=` 实参逐次传入；直呼不可实例化，经
`game_camera_ortho` / `game_camera_perspective` 构造。内部三合一：
投影（ortho / perspective）× 视图 × letterbox 适配，`mvp()` 为唯一
上传量（NDC 域拟合 × projection × view），同时承载逻辑 ↔ 物理坐标映射
与裁剪区换算。物理视口变化走 `.resized(pw, ph)` 重算 letterbox。

**[物理面对账]**（2026-11-11 手机实证定约）构造入参的 pw/ph 只是
设计意图（桌面恰好等于窗口尺寸）——`resized()` / 目标换面时以
**当前物理表面**重算 letterbox（投影/视图/逻辑面不动）。跨设备
（手机物理面 ≠ 桌面 800×600）不重对账 = fit_ndc 恒等映射 = 内容拉伸
满屏、letterbox 失效；对账后脚本零设备知识即可移植。

```python
cam = pygame.render.game_camera_perspective(58.0, 800, 600, 800, 600, 0.1, 300.0)
with screen.render_depth() as rt:
    pygame.gfxdraw.draw_batch(rt, buf, transform=spin, camera=cam)
```

##### <span class="c-func">with_view(view) -> GameCamera</span>

替换视图矩阵（3D 位姿 `Mat4`；2D 恒 Identity）。返回新 GameCamera。

##### <span class="c-func">mvp() -> Mat4</span>

letterbox 内聚 MVP（唯一上传量）。

##### <span class="c-func">physical_to_logical(x, y) -> tuple[float, float]</span>

物理点 → 逻辑点（事件坐标进脚本坐标系）。

##### <span class="c-func">resized(pw, ph) -> GameCamera</span>

物理视口尺寸变化（重算 letterbox；Camera 是 Copy——返回新对象）。

### <span class="c-class">ResourceAccess —— 资源工厂</span>

`access()` 产物。

##### <span class="c-func">shader(wgsl, label=None) -> Shader</span>

WGSL 源码编译。

##### <span class="c-func">buffer(size, label=None, usage="uniform") -> Buffer</span>

raw 缓冲（字节自管——相机定约 64B）。`usage`:
`"uniform"`（默认）/ `"indirect"` / `"storage"`。

##### <span class="c-func">mesh(layout, vertices, indices=None, index_bytes=None, index_format=None, floats=None, vertices_bytes=None, label=None) -> Mesh</span>

顶点网格。`layout` 布局预设：`pos3`(3) / `pos3uv2`(5) / `pos3color4`(7)
/ `pos3uv2color4`(9) / `corner2`(2) / `inst_pos2`(2)（GPU 粒子
instanced 通路）；`vertices` 扁平数值列表（按布局 stride 校验）；
`vertices_bytes` 原始字节（任意格式混用——struct.pack 形态）；
`vertices=None` 须同时给 `floats=N`（零填充容量预留）；`indices`
u16 列表（0..=65535）；**`index_bytes` 原始字节索引 + `index_format`
"u16"/"u32"**（高级口——大 mesh >65535 顶点 / LE 字节直喂，越界校
验调用方自担；两参数互斥——indices 列表口恒 u16）。

##### <span class="c-func">update_mesh(mesh, vertices, indices=None)</span>

动态几何——顶点（/索引）就地更新，免每帧重建。**容量以建时为准**
（超出 = wgpu 越界校验错；更大容量请重建）。indices 列表口恒 u16。

##### <span class="c-func">update_mesh_index_bytes(mesh, data, format="u16")</span>

**原始字节索引更新**（LE 直喂——u32 大 mesh 通路）。格式须与 mesh
建时 index_format 一致（不匹配抛 ValueError）；无索引 mesh 抛
ValueError（index 建立须走 mesh() 的 indices/index_bytes 口）；超
容量截断告警。

##### <span class="c-func">mesh.index_format() -> str | None</span>

`"u16"` / `"u32"`；无索引 = None。配套查询：`index_count()` /
`has_index_buffer()` / `index_buffer_size()`（字节容量）/ 
`vertex_buffer_size()`（copy/update 守卫基准）。

##### <span class="c-func">bind_group(bindings, label=None) -> BindGroup</span>

绑定组——`bindings = [(slot, kind, obj), ...]`；`kind`:
`"uniform"`（Buffer）/ `"texture"`（Surface 或 Texture）/
`"texture_data"`（`rgba32f` Texture——VS texelFetch 通路）/
`"sampler"`（Sampler 或 None = 默认线性 clamp）/ `"storage"` /
`"storage_rw"`（storage Buffer）。

##### <span class="c-func">pipeline(shader, mesh, bind_groups, topo="triangles", cull="none", depth_mode=None, depth_write=None, blend=None, wireframe=False, alpha_to_coverage=False, vertex_entry=None, fragment_entry=None, label=None) -> Pipeline</span>

渲染管线（按本 access 默认颜色格式建——不传可选参数 = 中性基座：
无深度 / 无剔除 / alpha 混合 / vs_main + fs_main）。

| 参数 | 可选值 | 语义 |
|---|---|---|
| topo | triangles / lines | 三角形 / 线段拓扑 |
| cull | none / back / front | 面剔除 |
| depth_mode | disabled / standard / reverse | 深度模式（standard = 近0远1；reverse = 近1远0——无限远投影/z-fighting 减少）|
| depth_write | bool | 深度写入开关（透明物体 / 天空盒：读深度但不写入）|
| blend | alpha / opaque / additive / multiply / none | 混合模式（additive = 发光/粒子；multiply = 阴影叠加）|
| wireframe | bool | GPU 线框（需 `Features::POLYGON_MODE_LINE`）|
| alpha_to_coverage | bool | MSAA A2C（植被 / alpha 裁切）|
| vertex_entry | str | 顶点着色器入口名（默认 vs_main——同 shader 多入口复用）|
| fragment_entry | str | 片元着色器入口名（默认 fs_main）|

**`depth_mode` 须配 `raw_render(depth=True)`**（深度目标严格配对）。

### 透明对象处理（四个可控层级）

| 层级 | 口 | 语义 |
|---|---|---|
| 管线级 | `pipeline(blend="alpha")` | 片元 alpha（WGSL 返回 `vec4(r,g,b,a)` 第四分量）参与混合；`"additive"` = 发光/粒子叠加；`"multiply"` = 阴影 |
| Surface 级 | `Surface.set_alpha(0..255)` | 面级整体透明度（`draw_surface` 时生效）；图片 alpha 通道（PNG 带透明内容 blit 自然透） |
| 会话序 | **画家序** | alpha 混合无深度排序——会话内绘制顺序 = 叠加顺序；最佳实践 = **先画 opaque 再画 transparent**，透明管线建议 `depth_write=False`（透明像素写深度会遮挡后续对象） |
| 窗口级 | `TRANSPARENT` 旗标 + `display.set_opacity(0..1)` | 创建期逐像素透出桌面（DX12 推导自动承载）+ 整窗均匀 alpha |

样张：`tilemap_layers_test.py` fx 层（`blend="alpha"` + WGSL `alpha 0.62` 水波 +
`depth_mode="disabled"`——透明管线标准形态）。

##### <span class="c-func">compute_pipeline(shader, bind_groups, entry="cs_main", label=None) -> ComputePipeline</span>

计算管线。

##### <span class="c-func">write_buffer(buf, data)</span>

数值列表（LE f32 bytes）、`Array` 句柄或 Mat4 直写（自管相机正道：
`ac.write_buffer(cam_buf, cam.mvp())`）。`Array` 直写不产生逐元素
`PyFloat`，大块数据走它。

##### <span class="c-func">write_buffer_u32(buf, ints)</span>

u32 列表写入（indirect 绘制参数等整数语义数据）。

##### <span class="c-func">sampler(mag="linear", min="linear", mipmap="linear", address="clamp", label=None) -> Sampler</span>

采样器。filter = linear / nearest；address = clamp / repeat / mirror /
border。**compare 语义 v2 再放**。

##### <span class="c-func">texture(size, rgba=None, kind="sampled", label=None) -> Texture</span>

GPU 纹理。`rgba` = RGBA8 字节列表（w×h×4，None = 零填充）；`kind`:
`"sampled"` / `"rgba32f"`（空数据纹理——GPU 侧写入）。

### <span class="c-class">Array —— 大数据句柄</span>

`Array(values, dtype="f32")`。数据在 Rust（一块连续字节），py 侧只有一个
偏移 + 元素数 + dtype；构造之后就没有逐元素 `PyFloat` 了。`values` 收
`list[数]`（整数也认）或 `bytes`（走 bytes 时必须给 dtype）。

| 成员 | 说明 |
|---|---|
| `dtype` | `"f32"` / `"u16"` / `"u32"` |
| `len()` | 元素个数（不用 `len()` 魔法方法——仓库槽位约定） |
| `at(i)` | 取一个元素，越界抛 IndexError |
| `slice(start, count)` | **视图**，共享同一块存储，零拷贝 |
| `tolist()` | 转 Python list——这一步才付逐元素代价 |
| `bytes()` | 转字节串（LE） |
| `chunks(n)` | 按 n 个元素切成 `list[bytes]` |
| `to_u16()` / `to_u32()` | 换索引宽度；**越界报错**（不回绕） |

`ac.mesh` / `ac.update_mesh` / `ac.write_buffer` 都收 `Array`：索引看
dtype 定 `index_format`（u16/u32），显式 `index_format=` 时以显式为准。
`indices=` 也照旧收 `list[int]`——小数据字面量没必要先包一层。

#### 哪些接口给 `Array`

大数据出口一律给句柄，**要素固定：浮点流 = `Array`（f32），索引 = `Array`
（u16/u32）**：

| 接口 | 给什么 |
|---|---|
| `modelparse.mesh()` | `positions` / `normals` / `uvs` / `colors` / `joints` / `weights` → f32；`indices` → u16（≤65535 顶点）或 u32 |
| `modelparse.bake()` | `times` / `locals` → f32 |
| `voxel.generate_mesh()` | 交错 `pos3+nrm3` → f32，索引 → u32 |
| `live2d.mesh(i)` | `positions` / `uvs` → f32，`indices` → u16 |
| `spine.render_commands()` | `vertices`（pos2+uv2 交错）/ `colors` → f32，`indices` → u16\|u32，`ranges` → u32 |
| `physics` 软体读数 | 粒子/速度 → f32，单元/边 → u32 |
| `ozz.model_matrices()` / `model_matrices_padded(n)` | 骨骼矩阵流 → f32 |
| `ozz.joint_positions_xy()` | 关节世界位（平铺 x,y）→ f32 |

**什么时候要 `.tolist()`**：只有在 Python 里按下标取、切片、或逐元素迭代
时才付这次拷贝。喂 GPU 的路径（`write_buffer` / `ac.mesh` / `add_baked`）
都直读 `Array`，不需要转换；需要长度的用 `.len()`，需要单个值的用 `.at(i)`，
只取一段的用 `.slice(start, count)`（视图，零拷贝）。

### <span class="c-class">Mesh —— 网格句柄</span>

##### <span class="c-func">vertex_count() -> int / index_count() -> int</span>

顶点数 / 索引数（无索引 = 0）。

##### <span class="c-func">has_index_buffer() -> bool</span>

是否带索引。

### <span class="c-class">Texture —— 纹理句柄</span>

##### <span class="c-func">size() -> tuple[int, int]</span>

像素尺寸。

### <span class="c-class">透明句柄</span>

`Shader` / `Buffer` / `BindGroup` / `Pipeline` / `ComputePipeline` /
`Sampler` / `ColorAttachment`——无方法的透明句柄。

### <span class="c-class">RawPass —— 直绘会话</span>

`with screen.raw_render(depth=False) as p:`（主屏版——**目标级扁平
形态**，2026-11-12 从会话摘除；离屏 Surface 版 =
`with surface.raw_render() as p:`）。命令记录制——`__exit__` 排程到
目标提交时点回放，**恒在游戏内容之上**；深度恒清 1.0。帧纪律 =
**flip 前任意时点**（present 统一消费叠加队列，登记序）——主 2D
词汇仍走 `with screen.render()` 会话（gfxdraw/font + fill/quad/blit）。

**[管线缓存]**（2026-11 定约）`set_pipeline` / `set_bind_group` 在当前
with 块内缓存生效——同一 `Pipeline`（Arc 指针）/同 slot 同 `BindGroup`
指针的重复设置被跳过（零冗余命令）；管线变更自动清 bind 缓存。设置
一次后块内持续生效，无需每帧重设。

**[交叉顺序定约]**（2026-11-12）raw 内容经叠加通道在 **present 时
回放，恒在本帧全部 gfxdraw 内容之上**——gfxdraw → raw → gfxdraw
的脚本序在呈现时**必然乱序**（后画的 gfxdraw 仍被压在 raw 之下）。
可靠的层级手段只有：① gfx×gfx 之间按登记序；② raw×raw 之间按登记
序（"盖在 3D 之上的 2D" = 再开一段无深度 raw 画图元）。另：同帧
`depth=True` 的深度附件**只供第一条 raw 通道**（第二条起为 None）——
3D 内容同帧只放一段带深度 raw。

##### <span class="c-func">set_pipeline(pipeline)</span>

绑定渲染管线（同块内同管线重复设置 = 缓存命中跳过）。

##### <span class="c-func">set_bind_group(index, group)</span>

绑定组（slot 从 0 起；同 slot 同组重复设置 = 缓存命中跳过）。

##### <span class="c-func">set_mesh(mesh) / draw_mesh(mesh)</span>

绑定网格 / 全量绘制便利形态。

##### <span class="c-func">draw(first, end) / draw_indexed(first, end)</span>

顶点范围 / 索引范围绘制。

##### <span class="c-func">set_scissor(x, y, w, h) / set_viewport(x, y, w, h, min_depth, max_depth)</span>

像素裁剪 / 视口。

##### <span class="c-func">draw_indirect(buf, offset) / draw_indexed_indirect(buf, offset)</span>

间接绘制（buffer 须 `usage="indirect"` + u32 参数写入）。

##### <span class="c-func">set_stencil_reference(value) / set_blend_constant(r, g, b, a)</span>

模板动态参考值 / 混合动态常量。

##### <span class="c-func">push_debug_group(label) / pop_debug_group() / insert_debug_marker(label)</span>

调试分组 / 标注（RenderDoc / Nsight 捕获用）。

### <span class="c-class">RawCompute —— 计算会话</span>

`with screen.raw_compute() as p:`（目标级扁平形态，同 raw_render
2026-11-12 摘除；离屏 Surface 版 = `surface.raw_compute()`）——
排程到 present 收口，独立 compute pass。

##### <span class="c-func">set_pipeline(pipeline)</span>

绑定计算管线。

##### <span class="c-func">set_bind_group(index, group)</span>

绑定组。绑定位按登记序自动排列，`index` 参数实际被忽略。

##### <span class="c-func">dispatch(x, y=1, z=1)</span>

工作组派发。

##### <span class="c-func">copy_buffer(src, dst, size)</span>

storage → uniform GPU 闭环。

##### <span class="c-func">copy_mesh_vertices(mesh, src, size)</span>

storage → mesh 顶点缓冲直搬（GPU 粒子 instanced 通路）。

##### <span class="c-func">copy_mesh_indices(mesh, src, size)</span>

storage → mesh **索引缓冲**直搬（动态索引通路——粒子重生序/实例筛
选 GPU 侧维护）。无索引 mesh（建时未给 indices/index_bytes）回放期
跳过 + 告警；超容量截断告警。

##### <span class="c-func">copy_buffer_to_texture(src, tex, bytes_per_row, w, h)</span>

storage → 采样纹理（**bytes_per_row 须 256 对齐**）。

(gpusettings-gpu-装配配置)=
### <span class="c-class">OcclusionProbe —— 遮挡查询探针</span>

`screen.occlusion_probe(count)` 建（见 [pygame.display](display.md) 的
Screen 节）。GPU 侧的可见性判定：把包围盒画进一条**只测深度、不写
颜色**的通道，看有多少采样通过深度测试——`0` = 全遮，非 0 = 有可见。

**为什么不是 batch 的一部分**：本层的 draw 全是入队，提交时三流还会
重排（填充 → 线 → 几何段），"在两次 draw 之间开一条查询"在这套模型里
没有语义。探针走叠加通道，一条独立 pass 里逐槽 `begin → draw → end`，
顺序即提交序。

**两条时序前提**（GPU 物理约束，不是设计选择）：

| | |
|---|---|
| 提交点 | 本帧 `pack` 之后、`flip` 之前（深度要承接场景内容） |
| 结果 | 永远是**上一帧**的（要等 GPU 跑完 + 回读） |

**槽位由调用方管理**：`test()` 传槽号，`results()` 原样带回。物体销毁
就不传它，下一帧它自然从结果里消失——没有 `remove()` / `clear()` 这类
会话状态。

**管线形态**：包围盒用 gfx 的 shape 管线 + `ColorWrites::EMPTY`（深度
照测、片元照跑，一个颜色通道都不写），所以探针在画面上零痕迹。这里
不能用 `StoreOp::Discard`——D3D12 的 render-pass discard 会把整个渲染
目标置为未定义，之前画好的场景一起消失。

#### <span class="c-func">test(items, camera=None) -> bool</span>

`items` = `[(slot, VertexBuf, Mat4), ...]`——槽号、包围盒、模型矩阵。
返回 `True` = 已提交；`False` = **没有提交**（本帧已提交过 / 帧还没
pack），不是"全部被遮挡"。

`camera` 与 `draw_batch` 同语义：不传 = 像素正交，传 = 按其投影×视图。
超出槽位容量的条目被丢弃并告警。**一帧只能提交一次**——单组 query
set，第二次会覆盖第一次。

#### <span class="c-func">results() -> [(slot, visible), ...]</span>

上一次提交的结果。首帧 / 未提交过返回空列表。Python 侧通常
`dict(probe.results())` 转成字典再查。

非阻塞：GPU 还没跑完就返回**再上一次**的值（实时循环里几乎不会发生
——一帧的 GPU 工作量远小于一帧的游戏逻辑）。

#### <span class="c-func">count() -> int</span>

槽位容量（建时定死；要更多就重建一个探针）。

```python
probe = screen.occlusion_probe(64)

with screen.render_depth() as r:
    r.fill((10, 11, 18))
    pygame.gfxdraw.draw_batch(r, wall, camera=cam)

probe.test([(obj.id, bbox, mvp)], camera=cam)   # 会话退出（pack）之后
vis = dict(probe.results())                     # 下一帧
if vis.get(obj.id, True):                       # 没结果就当可见
    ...
```

### <span class="c-class">GpuSettings —— GPU 装配配置</span>

`pygame.display.set_mode` 的 `gpu_settings=` kwargs 承载（**从平台
默认起手**应用字段——Android 默认 GL 等特判保留；**仅首次 GPU 装配
消费**——宿主先行装配形态走 display.md 的 env 通道）。

```python
gpu = pygame.render.GpuSettings(memory_hints="memory_usage",
                                power_preference="low_power")
screen = pygame.display.set_mode((800, 600), gpu_settings=gpu)
```

- `backends`：`"all"` / `"vulkan"` / `"dx12"` / `"metal"` / `"gl"`
  （逗号组合）——默认平台最优（Android = GL）
- `power_preference`：`"high_performance"`（默认）/ `"low_power"` /
  `"none"`
- `memory_hints`：`"performance"`（默认——分配器保池）/ `"memory_usage"`
  （省内存——频繁回收，**空项目 WS 实测 -47%**）
- `dx12_swapchain_kind`：`"hwnd"`（默认）/ `"visual"`（逐像素透明
  专属）

(surfacesettings-表面交换链配置)=
### <span class="c-class">SurfaceSettings —— 表面/交换链配置</span>

`set_mode` 的 `surface_settings=` kwargs 承载（仅首次装配消费）。

- `present_mode`：`"fifo"`（默认，三端通吃）/ `"fifo_relaxed"` /
  `"mail_box"` / `"immediate"` / `"auto_no_vsync"`
- `desired_maximum_frame_latency`：交换链帧数（默认 2；`1..=8`——
  1 更省内存）
- `sample_count`：MSAA（默认 1 = 关；渲染进表面的管线须同
  sample_count 建）
- `alpha_mode`：`"pre_multiplied"` / `"post_multiplied"` / `"opaque"`
  / `"auto"`（默认 None = 引擎定——透明窗口走 TRANSPARENT 旗标自动
  PreMultiplied，勿手动覆盖）
- `color_format` / `depth_format`：`"rgba8unorm"` / `"bgra8unorm"` /
  `"rgba8unorm_srgb"` / `"bgra8unorm_srgb"` / `"depth24plus"` /
  `"depth32float"` / `"depth24plus_stencil8"`（None = 引擎定）
