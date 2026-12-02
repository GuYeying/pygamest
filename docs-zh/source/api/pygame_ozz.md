# pygame_ozz

```{warning}
⚠️ **使用前必读**：本模块**编译默认不含**——feature `ozz` 门控且需
**nightly rustc**（上游 std::simd；wasm 需 simd128 target-feature）。
构建：`cargo +nightly build --features ozz`，否则
`import pygame_ozz` 即 ImportError。
```

3D 骨骼动画绑定——上游
[ozz-animation-rs](https://github.com/SlimeYummy/ozz-animation-rs)
（MPL-2.0，ozz-animation 的 Rust 移植）。**独立顶层 Python 模块**
（`import pygame_ozz` 直达）。

```{note}
[工具链] 上游使用 std::simd——**需 nightly rustc 构建**。feature `ozz`
门控（不在 default）。

[句柄] 五个类型各管一件事，互相不藏状态：
`Skeleton` 骨架资产 / `Clip` 关键帧资产 / `Sampler` 播放开关 /
`Pose` 一帧局部 TRS / `Mask` 每骨权重。
混合只有两个入口：`blend`（两层）和 `fold`（N 层）。

[数据流] `sampler.pose(phase)` → `Pose` →（可选 `blend`/`fold`）→
`skel.model_matrices(pose)`（每关节 16 f32 列主矩阵流，**f32 Array 句柄**
——蒙皮 mesh 直接接 GPU）。关节坐标走 `skel.joint_positions_xy(pose)`，
包围盒走 `skel.joint_bounds_xy(pose)`。

[测试链] `demo_skeleton()` / `demo_clip()` 内嵌 ozz playback 测试资产
（零资产直构）。
```

## <span class="c-func">函数</span>

#### <span class="c-func">demo_skeleton() -> Skeleton</span>

playback 测试资产直构（67 骨，零资产测试链）。

#### <span class="c-func">demo_clip(loop=True) -> Clip</span>

同一份内嵌动画资产直构（8.6 s，配 `demo_skeleton()`）。

#### <span class="c-func">blend(base, pose, w, rest, mask=None, mode="override", out=None) -> Pose</span>

两层混合：`base` 满权重打底，`pose` 按 `w` 掺进去。

```python
mixed = pygame_ozz.blend(walk, run, speed, rest)              # 速度混合
upper = pygame_ozz.blend(mixed, guard, aim, rest, mask)       # 上半身叠持枪
```

`rest` 是**栈级零位**（见下），必填；`mask` 只作用于 `pose` 这一层；
`mode="additive"` 时 `pose` 按"`rest⁻¹∘pose` 的增量"叠加，`w=0` 不改变底；
`out=` 传入已有 Pose 则原地写入并返回该句柄（省一次分配）。

#### <span class="c-func">fold(layers, rest, out=None) -> Pose</span>

N 层一次出最终 pose——每帧组装混合栈就用它，不要再串多次 `blend`：

```python
pose = pygame_ozz.fold([
    pygame_ozz.Layer(walk, 1.0 - speed),
    pygame_ozz.Layer(run, speed),
    pygame_ozz.Layer(guard, aim, upper),
], rest)
```

权重代数：对第 i 层第 j 根骨 `e = w·mask[j]`，显式权重
`p_i = e_i·Π_{k>i}(1 - e_k)`，缺额 `1 - Σp_i` 连续记到 `rest` 上。
所以"mask 只盖上半身、下半身保持底"不需要特例，也不会在低权重处被硬拽回
rest（ozz `BlendingJob` 默认 `threshold=0.1` 的跳变即来于此）。
`weight <= 0` 的层等价于不存在；additive 层排在所有 override 层之后按顺序叠加。

## <span class="c-class">类</span>

### <span class="c-class">Skeleton —— 骨架锚点</span>

#### <span class="c-func">Skeleton.from_bytes(bytes) -> Skeleton</span>

从 `.ozz` 骨架字节构建。文件 IO 走 `pygame.io.read(path)`：

```python
skel = pygame_ozz.Skeleton.from_bytes(pygame.io.read("skeleton.ozz"))
```

#### <span class="c-func">Skeleton.from_bones(bones) -> Skeleton</span>

直接把 `pygame_modelparse.mesh()["bones"]` 转成骨架（等价于
`SkeletonBuilder().add_bones()` 再 `from_bytes`，少一次字节往返）：

```python
skel = pygame_ozz.Skeleton.from_bones(mesh["bones"])
```

每项要 `name/parent/t/r/s`，父必须在子之前。

##### <span class="c-func">num_joints() -> int</span>

关节数。

##### <span class="c-func">id() -> int</span>

骨架指纹（骨名序列 + 父索引的 FNV-1a）。**跨骨架混合会被拒绝**：
`Pose`/`Mask` 自带指纹，`blend`/`fold` 一比对不上就抛 ValueError。

##### <span class="c-func">joint_names() -> list[str]</span> / <span class="c-func">joint_parents() -> list[int]</span>

骨名表 / 父索引（根 = -1），都按骨序。

##### <span class="c-func">joint_index(name) -> int | None</span>

按名反查骨号（未知名给 `None`，不抛）。

##### <span class="c-func">rest_pose() -> Pose</span>

静止姿态。它同时是混合栈的**零位**——所有 `blend`/`fold` 都要传它。

##### <span class="c-func">check(pose)</span>

校验关节数 + 骨架指纹；不符抛 ValueError。

##### <span class="c-func">mask(names, feather=1) -> Mask</span>

按骨名建 mask（权重 1.0）。`feather=n` 沿**子骨**方向把过渡带往下渗 n 层，
第 d 层权重 `1 - d/(n+1)`（n=1 时直接子骨 0.5）；显式列出的骨恒为 1.0。

##### <span class="c-func">model_matrices(pose) -> render.Array</span>

每关节 16 个 f32（列主序）。f32 `Array`：21 骨就 336 个数一次拷贝，
不产生 PyFloat；要按下标取骨矩阵就 `.tolist()` 一次。

##### <span class="c-func">model_matrices_padded(pose, max_bones) -> render.Array</span>

同上但补齐到 `max_bones`，空槽单位阵——着色器 `array<mat4x4<f32>, N>`
定长骨骼数组直接上传。超骨数抛 ValueError。

##### <span class="c-func">joint_positions_xy(pose) -> render.Array</span>

全部关节世界坐标，**平铺 x,y**（长度 = 2×关节数），f32 `Array`。

##### <span class="c-func">joint_bounds_xy(pose) -> tuple[float, float, float, float]</span>

关节 xy 包围盒 `(minx, miny, maxx, maxy)`——自适应缩放只要这 4 个数。

##### <span class="c-func">joint_basis_2d(pose) -> render.Array</span>

每骨 6 个数：关节位 (x, y) + 两根基向量在 xy 平面的投影方向。

### <span class="c-class">Pose —— 一帧局部 TRS</span>

**不带骨架**（只记骨数 + 指纹），所以能自由跨函数传递、复用缓冲。

#### <span class="c-func">n_joints() -> int</span> / <span class="c-func">skel_id() -> int</span>

#### <span class="c-func">joint(i) -> tuple[float × 10]</span>

第 i 根骨的 `t3 r4 s3`（四元数 `x,y,z,w`）。

#### <span class="c-func">set_joint(i, values)</span>

写一根骨（10 个数）。逐根改权重/清零根骨平移就靠它：

```python
trs = pose.joint(0)
pose.set_joint(0, [0.0, 0.0, 0.0] + list(trs[3:]))   # 根骨平移归零
```

#### <span class="c-func">to_locals() -> render.Array</span>

AoS 平铺（每骨 10 个数，长度 = 10×关节数）。与 `modelparse.bake()` 的
`locals` 同格式，可直接喂 `AnimationBuilder.add_frame()`。

#### <span class="c-func">copy_from(other)</span>

整份覆写（骨数/指纹不符抛 ValueError）。

### <span class="c-class">Clip —— 关键帧资产</span>

#### <span class="c-func">Clip.from_bytes(bytes, skel, loop=True) -> Clip</span>

从 `.ozz` 动画字节构建。

#### <span class="c-func">Clip.from_baked(skel, baked, loop=True, name="") -> Clip</span>

直接把 `pygame_modelparse.bake()` 的返回转成素材（读 `times` + `locals`）：

```python
clip = pygame_ozz.Clip.from_baked(skel, doc.bake(0, 30.0), True, "run")
```

`baked["bones"]` 与 `skel.num_joints()` 必须相等——**同一套骨序**的三份
mixamo 文件可以共用一个骨架建多段 Clip（骨名不参与采样，只按索引）。

##### <span class="c-func">duration() -> float</span> / <span class="c-func">num_tracks() -> int</span>

##### <span class="c-func">is_loop() -> bool</span> / <span class="c-func">set_loop(on)</span>

是否循环。**循环不是"到末帧停住"**：`Sampler.pose()` 对相位做
`rem_euclid(1.0)`，所以把 `t/duration` 直接传进来就是无缝循环。

##### <span class="c-func">sampler() -> Sampler</span>

开一个播放实例（同一段 Clip 可以开多个，各自独立）。

### <span class="c-class">Sampler —— 播放开关</span>

#### <span class="c-func">pose(phase) -> Pose</span>

采样：`phase` 是 0..1 的归一化动画时间（秒 → `phase_at(seconds)`）。
loop 时取模，非 loop 时钳到 [0, 1]。

```python
pose = sampler.pose(sampler.phase_at(t))
```

##### <span class="c-func">duration() -> float</span> / <span class="c-func">is_loop() -> bool</span> / <span class="c-func">set_loop(on)</span>

##### <span class="c-func">phase_at(seconds) -> float</span>

秒 → 归一化相位（loop 时取模，否则钳位）。

### <span class="c-class">Mask —— 每骨权重</span>

#### <span class="c-func">n_joints() -> int</span> / <span class="c-func">weight(joint) -> float</span> / <span class="c-func">names() -> list[str]</span>

### <span class="c-class">Layer —— 每帧组装的一层</span>

#### <span class="c-func">Layer(pose, weight, mask=None, mode="override")</span>

`fold` 的输入。`weight()` / `mode()` / `has_mask()` 可读回。

### <span class="c-class">Transition —— 权重包络</span>

过渡就是"把权重从 0 推到 1"，不碰姿态本身。

#### <span class="c-func">Transition(duration, curve="smoothstep")</span>

`curve` 取 `"linear"` / `"smoothstep"`。

##### <span class="c-func">step(elapsed) -> float</span>

时间 → 权重（0..1）。

##### <span class="c-func">elapsed_for(weight) -> float</span>

权重 → 时间（反解）。**打断/反向接续**用它，避免从 0 重来出现跳变：

```python
# 举枪途中改主意：从当前 0.37 的权重接着往回收
state.set_elapsed(fade.elapsed_for(0.37))
```

##### <span class="c-func">advance(state, dt) -> float</span>

推进 `TransitionState` 并给出权重（`state` 就是过渡进度，自带 `elapsed()`）。

### <span class="c-class">MotionExtractor —— 根运动提取</span>

#### <span class="c-func">MotionExtractor(root_joint=0)</span>

##### <span class="c-func">extract(pose, dt) -> (Pose, MotionDelta)</span>

返回的 Pose 根平移已清零（原地动画），`MotionDelta` 给
`translation()` / `rotation()` / `velocity()`。切动画或瞬移后必须 `reset()`，
否则第一帧会把整段位移当成增量。

##### <span class="c-func">reset()</span>

## <span class="c-class">SkeletonBuilder —— 用数据造骨架</span>

上游 `ozz-animation-rs` 只有读侧（`Skeleton::from_archive`），没有 builder
/writer，所以本 crate 在 `build.rs` 里按读侧格式反推了写出器：写出来的
就是标准 `.ozz` 字节，`Skeleton.from_bytes` 认。

#### <span class="c-func">SkeletonBuilder()</span>

#### <span class="c-func">add_joint(name, parent, translation, rotation, scale)</span>

`parent` 传 -1 为根，**父必须在子之前加**（顺序就是骨号）；
`rotation` 是 `[x, y, z, w]` 单位四元数。

#### <span class="c-func">add_bones(bones)</span>

一次把 `mesh()["bones"]` 整批转成关节。

#### <span class="c-func">count() -> int</span> / <span class="c-func">to_bytes() -> bytes</span>

## <span class="c-class">AnimationBuilder —— 逐帧攒动画</span>

#### <span class="c-func">AnimationBuilder(name="")</span>

#### <span class="c-func">add_frame(time, locals)</span>

一帧：`time` 是秒（首帧从 0 起），`locals` 是**全骨平铺的 10×骨数**
个数。收 `render.Array`（f32）或 list。

#### <span class="c-func">add_baked(baked)</span>

一次把 `modelparse.bake()` 的返回整批加进来。

#### <span class="c-func">count() -> int</span> / <span class="c-func">duration() -> float</span> / <span class="c-func">to_bytes() -> bytes</span>

写出时会做两件"数据整理"，都不改变每一帧的姿态：

- **时间点归一化**：ozz 的 `ratio`（0..1）直接与存档里的 timepoints 比大小，
  所以存档 timepoints 必须是比例值；`add_frame()` 照旧收秒。
- **四元数半球对齐**：ozz 的插值是 `nlerp`（纯 lerp + 归一，**没有最短路径
  判断**）。同一根骨相邻两帧若四元数反号，插值会走长弧。写出时按骨逐帧
  翻符号，保证 `dot ≥ 0`。

## 两个目标场景

**走路 ↔ 跑步（速度混合）**：两段 Clip 各一个 Sampler，共用一个时钟，
`phase = t / clip.duration()` 各自取模——速度不同也不会跑飞：

```python
p_walk = s_walk.pose(s_walk.phase_at(t))
p_run = s_run.pose(s_run.phase_at(t))
pose = pygame_ozz.blend(p_walk, p_run, speed, rest)
```

**原地持枪 + 走路（上半身 mask）**：mask 按骨名建，持枪权重走 Transition：

```python
upper = skel.mask(["mixamorig:Spine", "mixamorig:Spine1", "mixamorig:Spine2",
                   "mixamorig:Neck", "mixamorig:Head",
                   "mixamorig:LeftArm", "mixamorig:RightArm"], 2)
aim = fade.advance(fade_state, dt)          # 0.2 s smoothstep
pose = pygame_ozz.fold([
    pygame_ozz.Layer(p_walk, 1.0 - speed),
    pygame_ozz.Layer(p_run, speed),
    pygame_ozz.Layer(p_gun, aim, upper),
], rest)
```

进混合前的三项归一化（三份 mixamo 素材都适用）：

1. **根骨平移归零**：三份文件的根骨 `t` 不同（walking 0 / running 2.8），
   混合前统一按 0 写回，否则会被加权成半截偏移；
2. **按骨索引对齐**：骨名带 `mixamorig:` 前缀、根骨名每份不同
   （`Armature` / `.001` / `.002`），只要骨序一致就共用**一个** Skeleton；
3. **相位取模**：`t / duration` 交给 loop 的 Sampler 处理，不要自己 clamp
   到 1（那会停在末帧）。

## 渲染集成

`pygame.gfxdraw.draw_ozz_bones(f, skel, pose, scale=80.0, cx=0.0, cy=0.0,
transform=None)` 绘制骨架骨骼线；`draw_ozz_quads(f, skel, pose, ...)` 画骨段
方盒。两者都是 `(skel, pose)` 两个句柄，**不持有任何播放状态**：

```python
pose = sampler.pose(sampler.phase_at(t))
with screen.render() as f:
    pygame.gfxdraw.draw_ozz_bones(f, skel, pose, scale=80.0)
```

完整演示：速度混合 + 上半身 mask 见
`pygame-rs-dev/examples/pure_examples/animation/ozz/ozz_blend.py`；
基础采样 + 自动适配见同目录 `ozz.py`。
