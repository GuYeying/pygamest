# pygame_physics

rapier 米制物理——刚体 / 碰撞体 / 固定步长积分 / 射线查询 / 碰撞事件，
附 GPU 调试线渲染套件。**独立顶层模块**（`import pygame_physics`）。

接口保持 rapier 0.36 原生词汇（第三方库等价物，不做 pygame 化）——
配置全部走构造 kwargs（如 `RigidBodyBuilder("dynamic",
translation=...)`）。

```{note}
[双维度] 单模块双维度：2D 类**无后缀**（`PhysicsWorld` 等，随
`physics2d` feature）、3D 类带 **3D 后缀**（`PhysicsWorld3D` 等，随
`physics3d` feature）——可双开，同名类分属不同后缀互不冲突。

[坐标契约] 物理世界 = **米制、y 向上、原点在视口中心**——与 pygame
像素坐标（y 向下、左上原点）不同系，调试线独立成景。

[帧序] event 泵 → `step_frame(dt)` → `collect` → 游戏会话绘制 →
`t.draw_debug(renderer, sink)`（叠加通道）→ `flip`——调试线必须在
render 会话之后、flip 之前（画家序；放会话内会被游戏 batch 覆盖）。

[rapier 行为] 默认把静止体画暗（亮度 ×0.2）——"物体不动就变暗"是
rapier 睡眠状态编码，非 bug。

[handle] `insert()` 返回的 handle 是**不透明 int**（黑盒，回传给查询
方法即可，勿自行解包）；无效 handle 一律 ValueError。
```

## <span class="c-func">函数</span>

#### <span class="c-func">collect(world, draw, sink)</span>

2D 物理状态 → 线段流（每帧渲染前调用；sink 内部先清后收，零分配
复用）。

- :param world: 物理世界
- :type world: PhysicsWorld
- :param draw: 渲染内容位集
- :type draw: DebugDraw
- :param sink: 线段收集器
- :type sink: LineSink

#### <span class="c-func">collect3d(world, draw, sink)</span>

3D 版——`PhysicsWorld3D` / `DebugDraw3D` / `LineSink3D`。

## <span class="c-class">2D 类面</span>

### <span class="c-class">PhysicsWorld —— 物理世界</span>

#### <span class="c-func">PhysicsWorld(gravity=(0, -9.81), dt=1/60)</span>

建世界。`gravity` 米/秒²（y 向上为正）；`dt` 固定步长秒。

##### <span class="c-func">step_frame(real_dt) -> int</span>

真实帧距累积积分（内部固定步长；上限节流防死亡螺旋）——返回实际
执行步数，0 = 余量不足一步。碰撞事件仅此路径收集。

- :type real_dt: float
- :rtype: int

##### <span class="c-func">step()</span>

固定步长积分一次（不经事件收集）。

##### <span class="c-func">set_dt(dt)</span>

设固定步长（秒）。

- :type dt: float

##### <span class="c-func">sim_time() -> float</span>

已仿真时长（秒；与真实时间解耦）。

- :rtype: float

##### <span class="c-func">insert(body_builder, collider_builder) -> tuple[int, int]</span>

插入刚体 + 碰撞体——返回 `(body_handle, collider_handle)`。
builder **一次性消费**（二次 insert 抛 ValueError，重建再插）。

##### <span class="c-func">insert_soft_body(soft_body_builder) -> int</span>

插入软体——返回 `soft_body_handle`（builder 一次性消费）。软体自建
隐藏根刚体与碰撞面，粒子在 `step_frame` 内推进（无独立步进入口）。

##### <span class="c-func">remove_soft_body(h) -> bool</span>

移除软体（连带根刚体与碰撞面）。

##### <span class="c-func">soft_body_particles(h) -> Array</span>

粒子当前世界位置（米）——变形态的唯一读数口。

##### <span class="c-func">soft_body_cells(h) / soft_body_edges(h) -> Array[u32]</span>

网格单元（`(i, j, k)` 三角）与约束边（`(i, j)`）的拓扑表——配合
`soft_body_particles` 自行填充绘制（软体线框只画边，填充色面要自己拼）。

##### <span class="c-func">set_particle_position(h, index, pos)</span>

瞬移单个粒子（拖拽/重置用；越界下标抛 ValueError）。

##### <span class="c-func">translation(h) -> tuple[float, float]</span>

刚体平移（米，世界系）。

##### <span class="c-func">rotation(h) -> float</span>

刚体姿态（弧度）。

##### <span class="c-func">linvel(h) -> tuple[float, float]</span>

线速度（米/秒）。

##### <span class="c-func">is_sleeping(h) -> bool</span>

静止体休眠态。

##### <span class="c-func">set_translation(h, pos)</span>

瞬移（自动唤醒）。

- :type pos: tuple[float, float]

##### <span class="c-func">set_rotation(h, angle)</span>

设姿态（弧度；自动唤醒）。

##### <span class="c-func">set_linvel(h, vel)</span>

设线速度（自动唤醒）。

- :type vel: tuple[float, float]

##### <span class="c-func">set_angvel(h, w)</span>

设角速度（自动唤醒）。

##### <span class="c-func">apply_impulse(h, impulse)</span>

施加冲量（自动唤醒）。

- :type impulse: tuple[float, float]

##### <span class="c-func">wake_up(h)</span>

唤醒休眠体。

##### <span class="c-func">set_gravity(g)</span>

改重力（下一帧生效）。

- :type g: tuple[float, float]

##### <span class="c-func">remove_body(h) -> bool</span>

移除刚体（连带其全部碰撞体）；返回是否存在并已移除。

##### <span class="c-func">create_joint(kind, body1, body2, rest_length=None, stiffness=None, damping=None, anchor1=None, anchor2=None, contacts_enabled=False, max_distance=None, limits=None, motor_velocity=None, motor_max_force=None, motor_factor=None, axis=None) -> int</span>

脉冲关节创建——返回关节句柄（`remove_joint` 消费）。

- `"spring"`：弹簧——`rest_length` 自然长（米）、`stiffness` 刚度、
  `damping` 阻尼（三者必填）
- `"fixed"`：刚性焊接（两体成一体）
- `"revolute"`：转动铰（`limits` 弧度制行程）
- `"prismatic"`：滑动导轨（`axis` 缺省 `(1, 0)`；`limits` 米制行程）
- `"rope"`：绳索（`max_distance` 必填；只拉不推，长度上限）

- :param anchor1/2: 各自体的局部系锚点（米，缺省质心）
- :param contacts_enabled: 两体间碰撞保留（缺省 False——互连体在铰点处
  互相顶开只会抖）
- :param limits: 自由轴行程 `(lo, hi)`（缺省不限——门开合角度限制）
- :param motor_velocity: 马达目标速度（revolute 弧度/秒、prismatic
  米/秒；给了即开速度马达——车轮 / 传送带 / 自动门）
- :param motor_max_force: 马达最大力（缺省 1000；太小推不动、太大过冲）
- :param motor_factor: 马达阻尼系数（缺省 1.0）
- ⚠️ **panic 注意**：`rest_length ≤ 0` 会触发上游断言 panic——绑定层
  已防线（ValueError），但请勿绕过绑定直接构造
- ⚠️ **debug**：`DebugDraw(joints=True)` 后 rapier 自绘关节线

```python
# 转动门：限 0~90°，马达以 1.5 rad/s 推开
world.create_joint(kind="revolute", body1=frame, body2=door,
                   limits=(0.0, 1.5708), motor_velocity=1.5)
```

##### <span class="c-func">remove_joint(h) -> bool</span>

移除脉冲关节；返回是否存在并已移除。

##### <span class="c-func">joint_bodies(h) -> tuple[int, int]</span>

关节两端刚体句柄 `(body1, body2)`。

##### <span class="c-func">joint_limits(h, axis) -> tuple[float, float] | None</span> / <span class="c-func">set_joint_limits(h, axis, lo, hi)</span>

读/改该轴限位——**运行时改，不重建关节**。`axis` 收
`"lin_x"` / `"lin_y"` / `"ang_x"`（`"x"` / `"y"` / `"ang"` 是别名）。

```python
world.set_joint_limits(door_joint, "ang_x", 0.0, 2.5)   # 门被踹开后放开行程
```

##### <span class="c-func">joint_motor(h, axis) -> tuple[float, float, float] | None</span> / <span class="c-func">set_joint_motor(h, axis, target_vel=None, target_pos=None, max_force=None)</span>

读/改马达。速度模式给 `target_vel`（弧度/秒 或 米/秒）；位置伺服给
`target_pos`（内部刚度 1e4、阻尼 1e2）；`max_force` 是力矩/推力上限。
原来没装马达的会自动按力模式装上——三个参数都可省，可只改其中一个。

```python
world.set_joint_motor(cannon, "lin_x", None, 0.0, 8000.0)  # 归位伺服
```

##### <span class="c-func">set_joint_motor_model(h, axis, model)</span>

马达模型：`"force"`（力模式，缺省）/ `"acceleration"`（加速度模式——
质量无关，多个同款马达同步转用它）。

##### <span class="c-func">set_joint_enabled(h, enabled)</span> / <span class="c-func">is_joint_enabled(h) -> bool</span>

临时断开/接上关节（锚点与参数都保留）——抓取挂起、电梯临时失控。

##### <span class="c-func">num_joints() -> int</span> / <span class="c-func">num_multibody_joints() -> int</span>

当前脉冲关节 / 多体关节数量。

##### <span class="c-func">create_multibody_joint(kind, body1, body2, anchor1=None, anchor2=None, contacts_enabled=False, limits=None, motor_velocity=None, motor_max_force=None, motor_factor=None, axis=None) -> int</span>

**多体关节**（multibody joint）创建——与 `create_joint` 的脉冲关节
分属不同求解器：多体关节把一串刚体硬绑成**一棵树**（只解约束、不做
两两冲量迭代），臂/绳/机甲腿这类刚性传动链用它，比弹簧链稳得多。
返回关节句柄（`remove_multibody_joint` 消费）。

- :param kind: `"revolute"`（转动铰，单轴）/ `"prismatic"`（滑动导轨）/
  `"fixed"`（焊死）
- :param body1: 父体句柄（须已在链上，或本身就是链根）
- :param body2: 子体句柄（挂到 body1 之下）
- :param anchor1: 父体局部系锚点（米，缺省质心）
- :param anchor2: 子体局部系锚点（米，缺省质心）
- :param contacts_enabled: 两体间碰撞是否保留（缺省 False——相邻节
  在铰点处互相顶开只会抖）
- :param limits: 自由轴行程 `(lo, hi)`（弧度 / 米；缺省不限——关节
  角度限位是机械臂不自我对折的关键）
- :param motor_velocity / motor_max_force / motor_factor: 速度马达
  （多体链驱动轮 / 履带）
- :param axis: 导轨轴（prismatic 用，体 1 局部系；缺省 `(1, 0)`）

##### <span class="c-func">remove_multibody_joint(h)</span>

移除多体关节（子树按 rapier 语义脱离父链）。

##### <span class="c-func">solve_ik(body, target, angle=None, max_iters=20, damping=1.0, offset=None, damp_velocity=True)</span>

**雅可比逆运动学**（multibody IK，rapier `inverse_kinematics`）：
把 `body` 所在的那条链解成让 `body`（或其局部某点）落到 `target` 的
姿态。求解是**位移式**的——直接改广义坐标，位移当场生效并同步回刚体
（`translation` / `rotation` 立刻可读），下一帧 `step_frame` 从新姿态
继续积分，所以典型用法是每帧解一次。

- :param body: 链上任一节（通常给末端；求解沿它到链根的支路）
- :param target: 目标位置（米，世界系）
- :param angle: 目标朝向（弧度）。**缺省只解位置**（约束轴 = 纯平移）；
  给了就连朝向一起解——代价是"够不到的目标"会把链锁在当前朝向
- :param max_iters: 迭代上限（缺省 20；10 对移动目标明显滞后——一帧只
  走一半路，实测平均误差差一个量级）
- :param damping: 阻尼系数（缺省 1.0；调小更快但会过冲，调大到 3.0 明显迟钝）
- :param offset: 该节**局部系**下要落到 target 的点（缺省刚体原点；
  机械臂给指尖 `(半节长, 0)`，否则球会压在节中心、尖端戳出去）
- :param damp_velocity: 解完把该链的广义速度归零（缺省 True）。
  IK 只改位置不改速度，不归零则重力速度逐帧累积，整条臂会持续下垂
- ⚠️ **完全伸直的初态是奇异位形**：首帧会跳到镜像解，初态请摆成微弯
- **目标先收进"可达球"再解**：半径 = 各节杆长之和 + `offset` 长度，取
  0.98 倍；超出时按方向等比拉回。rapier 的 DLS 对够不到的目标没有任何
  保护，只会一路把关节推到限位——那是"远目标瞎转"的起点。够不到时指尖
  停在球面上、误差正好等于距离差，不漂移也不抖
- **关节限位由绑定层兜底**：rapier 的 DLS 不读 `limits`，解出的位移按
  限位逐轴夹紧后才落地；顶到限位的关节在后续重解里冻结，让其余关节补
- ⚠️ **限位角落仍可能落进局部极小**：首节顶死在限位上、其余节构不成解
  时，DLS 会停在那儿（米级误差），这不是距离约束能覆盖的场景
- ⚠️ **链上刚体开 `sensor=True`**：折叠时相邻节不该互相绊住

```python
world.solve_ik(arm[-1], goal, offset=(LINK / 2, 0.0))   # 指尖追 goal
```

##### <span class="c-func">drain_events() -> list[tuple[str, int, int]]</span>

排空自上帧以来的碰撞事件——`[(kind, h1, h2), ...]`，`kind` =
`"started"` / `"stopped"`。**仅 `events=True` 的碰撞体产生事件**
（传感器触发器同此通道）；每帧调用一次，通道缓冲按步累积。

##### <span class="c-func">drain_force_events() -> list[tuple[int, int, float, float]]</span>

排空冲击力事件——`[(h1, h2, 总力幅值, 最大接触力幅值), ...]`。
**仅 `force_events=True` 的碰撞体产生**（`force_threshold` 设门槛，
总力幅值超过才发——落体伤害判定/击打反馈的判定源）。

##### <span class="c-func">set_collider_groups(handle, memberships, filter)</span>

运行时改碰撞分组（句柄取自 `drain_events` / `drain_force_events`
或 `insert` 产物——换阵营/临时免伤的运行时开关）。

##### <span class="c-func">cast_ray(origin, dir, max_toi=None) -> tuple[int, float] | None</span>

射线查询——命中返回 `(collider_handle, 距离)`。`dir` 非单位向量按其
模长定射线长；`max_toi` 为其倍数上限（None = 缺省 100.0）。
**⚠️ 时序契约：insert 后须至少 step 一次方可查询**（broad_phase
时序——实测立即查询返回 None）。

##### <span class="c-func">cast_ray_filtered(origin, dir, max_toi, filter) -> tuple[int, float] | None</span>

带过滤的射线——`filter` 收 `"default"` / `"only_fixed"` /
`"exclude_dynamic"` / `"only_dynamic"` / `"exclude_sensors"`。相机避障只
撞静态用 `only_fixed`，触发器（sensor）不该挡射线用 `exclude_sensors`。

```{note}
`filter` 是位置参数（`max_toi` 可传 `None` 占位）：
`world.cast_ray_filtered((0, 6), (0, -1), None, "only_fixed")`。
```

##### <span class="c-func">cast_ray_voxel(origin, dir, max_toi=None) -> tuple | None</span>

**体素专用射线**——只认 `kind="voxels"` 的碰撞体，命中返回
`(collider_handle, 距离, (nx, ny), (i, j), (cx, cy))`：被击中的**格子
坐标** + 该格世界系中心。普通 `cast_ray` 只告诉你撞到哪块地形，挖/建要
自己反算格号——这个直接给答案（准星 / 挖矿 / 放置方块）。

```python
hit = world.cast_ray_voxel(cam_pos, aim_dir)
if hit is not None:
    _, _, _, (i, j), center = hit
    world.set_voxel(terrain, i, j, False)   # 挖掉准星对着的那一格
```

##### <span class="c-func">set_voxel(collider, i, j, add)</span>

体素形状**原位编辑**：`add=True` 填充该格、`False` 挖掉。collider 自带
脏标记，下一步 `step` 自动刷新 broadphase / narrowphase，不用手动
update。非体素形状报 `ValueError`。

##### <span class="c-func">intersection_pair(h1, h2) -> bool</span>

两碰撞体当前是否相交。

##### <span class="c-func">add_collider(body_handle, collider_builder) -> int</span>

给**已有刚体**再挂一个碰撞体——返回新的 collider 句柄（builder 一次性
消费）。单刚体多碰撞体 = 复合形状的运行时正解（`insert` 只收一个）。

```python
body, _ = world.insert(RigidBodyBuilder("dynamic"), ColliderBuilder("cuboid", hx=0.4, hy=0.6))
world.add_collider(body, ColliderBuilder("ball", radius=0.25, translation=(0.0, 0.75)))
```

##### <span class="c-func">remove_collider(collider_handle) -> bool</span>

单独摘除一个碰撞体（刚体保留）；无效句柄返回 False。

##### <span class="c-func">apply_force(h, force)</span>

施加**持续力**（牛顿）。⚠️ 力每步积分后清零，要持续推就**每帧都调一次**。

- :type force: tuple[float, float]

##### <span class="c-func">add_force_at_point(h, force, point)</span>

在**世界点**施力（自带力臂力矩——击打/偏心推力的自然来源）。

- :type force: tuple[float, float]
- :type point: tuple[float, float]

##### <span class="c-func">apply_torque(h, torque)</span> / <span class="c-func">apply_torque_impulse(h, torque)</span>

持续力矩 / 角冲量（一次解除角动量）。

##### <span class="c-func">apply_impulse_at_point(h, impulse, point)</span>

在世界点施加冲量（球棒击球：冲量 + 由力臂产生的角冲量）。

##### <span class="c-func">reset_forces(h)</span>

清零累积的力与力矩（关掉推进器/风力时的收尾）。

##### <span class="c-func">angvel(h) -> float</span> / <span class="c-func">mass(h) -> float</span>

角速度（弧度/秒）/ 总质量（千克，由碰撞体密度累加；fixed 体为 0）。

##### <span class="c-func">gravity_scale(h) -> float</span> / <span class="c-func">set_gravity_scale(h, scale)</span>

逐体重力缩放（0 = 悬浮，负数 = 反重力——气球/羽毛/失重区）。

##### <span class="c-func">set_body_type(h, kind)</span>

运行时切类型：`"dynamic"` / `"fixed"` / `"kinematic"`（拾取物变平台、
碎块变静止、复活体归位）。

##### <span class="c-func">set_locked_axes(h, lock_translations=None, lock_rotations=None)</span>

运行时锁自由度（门只允许转、电梯只允许升）。传 `None` = 该项不动。

##### <span class="c-func">set_next_kinematic_translation(h, pos)</span> / <span class="c-func">set_next_kinematic_rotation(h, angle)</span>

位置式运动学的**目标位姿**——下一帧按 dt 插值过去并产生真实速度
（推箱/载人的正解）。直接 `set_translation` 是瞬移，推不动别人。

##### <span class="c-func">set_ccd_enabled(h, enabled)</span> / <span class="c-func">is_ccd_enabled(h) -> bool</span>

运行时开关连续碰撞检测（子弹/高速碎片）。

##### <span class="c-func">set_linear_damping(h, damping)</span> / <span class="c-func">linear_damping(h) -> float</span>

运行时改线性阻尼（建体参数 `linear_damping=` 的运行期版本，下一步积分
生效）。`0` = 太空/无衰减；`0.1` 像空气阻力缓慢减速；`1.0` 起很快停
（速度按 `v·e^(-damping·t)` 衰减）。

##### <span class="c-func">set_angular_damping(h, damping)</span> / <span class="c-func">angular_damping(h) -> float</span>

运行时改角阻尼（自旋衰减；球在地面滚动 rapier 无滚动阻力，想让它停
就靠这个）。

##### <span class="c-func">set_can_sleep(h, enabled)</span> / <span class="c-func">can_sleep(h) -> bool</span>

运行时开关休眠（建体参数 `can_sleep=` 的运行期版本）。rapier 用阈值
实现：关掉 = 线性/角休眠阈值置 `-1`，该体永不入睡（持续受到微小力的
浮空/贴地体不被休眠吞掉）。

##### <span class="c-func">sleep(h)</span>

立即置休眠（静物凑一批省算力）。

##### <span class="c-func">set_collider_friction(handle, coefficient)</span> / <span class="c-func">set_collider_restitution(handle, coefficient)</span>

运行时改摩擦 / 弹性（冰面、粘地、弹垫开关）。

##### <span class="c-func">set_collider_density(handle, density)</span>

改密度（质量随体积重算——搬箱子手感）。

##### <span class="c-func">set_collider_sensor(handle, sensor)</span> / <span class="c-func">is_sensor(handle) -> bool</span>

运行时切传感器（拾取判定区临时启用/关闭）。

##### <span class="c-func">collider_translation(handle) -> tuple[float, float]</span>

碰撞体世界位置（挂在刚体上时 = 刚体位姿 ⊕ 局部偏移）。

##### <span class="c-func">collider_aabb(handle) -> tuple[float, float, float, float]</span>

世界系包围盒 `(minx, miny, maxx, maxy)`（视野剔除 / 范围技判定）。

##### <span class="c-func">collider_body(handle) -> int | None</span>

反查所属刚体（事件里的碰撞体 → 是哪个物体）。

##### <span class="c-func">collider_rotation(handle) -> float</span>

碰撞体世界转角（弧度；挂在刚体上 = 刚体转角 ⊕ 局部转角）。

##### <span class="c-func">set_collider_translation(handle, pos)</span> / <span class="c-func">set_collider_rotation(handle, angle)</span>

**只改碰撞体**、刚体不动——脚底碰撞盒前移、复合形状摆位、踩点微调。

##### <span class="c-func">set_collider_shape(handle, builder)</span>

**换形状但保留句柄**——剑挥到一半变盾、怪物变形、破门换缺口碰撞体；
质量属性随之刷新，碰撞体在刚体上的局部位姿保持不变。`builder` 不消费。

```python
world.set_collider_shape(hand_collider, ColliderBuilder("ball", radius=0.35))
```

##### <span class="c-func">cast_ray_and_get_normal(origin, dir, max_toi=None) -> tuple[int, float, float, float] | None</span>

带表面法线的射线查询——`(handle, 距离, nx, ny)`（墙面贴附 / 反弹方向）。

##### <span class="c-func">cast_shape(pos, vel, shape, angle=None, max_toi=1.0) -> tuple[int, float, float, float] | None</span>

**形状扫掠**——`(handle, 距离, n1x, n1y)`。比射线粗，但不会从细缝漏过
（角色胶囊贴地判定）。`shape` 直接给一个 `ColliderBuilder`
（**不被消费**，可反复用）。

##### <span class="c-func">project_point(point, max_dist=None) -> tuple[int, float, float, bool] | None</span>

最近点投影——`(handle, x, y, 是否在内部)`（寻路 / 贴墙 / 最近敌人）。

##### <span class="c-func">intersect_point(point) -> list[int]</span>

包含该点的所有碰撞体句柄（点选 / 多层命中）。

##### <span class="c-func">intersect_shape(pos, shape, angle=None) -> list[int]</span>

**形状重叠查询**（不扫掠、不推进时间）——"这一片区域站着谁"、爆炸范围、
放置物是否撞墙。`shape` 给 `ColliderBuilder`，不消费。

##### <span class="c-func">contact_pair(h1, h2) -> list[tuple[float, float, float, float, float]]</span>

两碰撞体的**接触流形**——`[(px, py, nx, ny, 深度), ...]`，世界系接触点 +
法线 + 穿透深度（斜坡法线、踩点位置都在这儿）。未接触返回空表。

##### <span class="c-func">contact_pairs() -> list[tuple[int, int, list]]</span> / <span class="c-func">contact_pairs_with(h) -> list[tuple[int, int, list]]</span>

**当前所有接触对**——每项 `(h1, h2, [(px, py, nx, ny, 深度), ...])`，只含
真有接触点的对。全局受力统计 / 落脚点扫描 / 接触音效批处理用它，
`contact_pairs_with(h)` 只要该碰撞体参与的那些（脚下踩着什么）。

##### <span class="c-func">alpha() -> float</span>

渲染插值系数（0..1，距上一步的进度）——把位姿在前后两帧之间插值，
60Hz 物理跑在 144Hz 屏幕上才不抖。

##### <span class="c-func">num_bodies() -> int</span> / <span class="c-func">num_colliders() -> int</span>

当前存活的刚体 / 碰撞体数。

##### <span class="c-func">set_solver_iterations(n)</span>

约束求解迭代次数（缺省 4；调高更稳更慢——堆叠/长链抖的时候先动这个）。

##### <span class="c-func">center_of_mass(h) -> tuple[float, float]</span>

世界系**质心**——注意不等于 `translation`：复合形状的质心往往不在几何
中心（施力点、重心可视化、翻倒判定都该用它）。

##### <span class="c-func">set_additional_mass(h, mass)</span>

在碰撞体质量之外加一份附加质量（载货/卸货、受击变重）。⚠️ **下一步
`step` 后才进 `mass`**（rapier 在世界步里重算质量属性）；rapier 没有读取
口，总重读 `mass(h)`。

##### <span class="c-func">recompute_mass(h)</span>

按当前全部碰撞体重算质量属性——换了碰撞体密度后调用
（`set_collider_shape` 已经自动刷新，一般不用手动调）。

##### <span class="c-func">dominance_group(h) -> int</span> / <span class="c-func">set_dominance_group(h, group)</span>

支配组（-127..127）：同组/异组按 rapier 规则决定谁推得动谁——玩家推得动
箱子、箱子推不动玩家 = 组号差。

##### <span class="c-func">set_enabled(h, enabled)</span> / <span class="c-func">is_enabled(h) -> bool</span>

整块刚体临时失效（掉线单位 / 隐藏平台）：不参与碰撞与积分，位姿保留。
和 `sleep()` 不同——休眠只是省算力，禁用是真的不参与。

##### <span class="c-func">soft_body_velocities(h) -> Array</span>

粒子速度列（风吹布、读抖动强度）。

##### <span class="c-func">set_particle_velocity(h, index, vel)</span>

设单个粒子速度（爆炸冲击/被风扇吹）。

##### <span class="c-func">soft_body_particle_count(h) -> int</span> / <span class="c-func">soft_body_volume(h) -> float</span>

粒子数 / 当前面积（压力软体的"充气程度"）。

##### <span class="c-func">set_soft_body_volume_factor(h, factor)</span>

运行时改目标面积倍率（呼吸 / 充气放气）。

##### <span class="c-func">set_particle_pinned(h, index, pinned)</span> / <span class="c-func">particle_is_pinned(h, index) -> bool</span>

**运行时钉住/松开**某个粒子（钉住 = 无限质量，按速度或目标点运动）——
抓布料一角、松手掉落。构造期的 `pinned_particles` 是同一件事的初值。

##### <span class="c-func">set_particle_kinematic_target(h, index, pos)</span>

给**钉住的**粒子一个目标点，下一步平稳移过去（悬挂物被搬运 / 晾衣绳拉走）。

##### <span class="c-func">soft_body_apply_force(h, force)</span> / <span class="c-func">soft_body_apply_impulse(h, impulse)</span>

整体施加持续力 / 瞬时冲量（风场、爆炸）。力是累积量，逐帧给、要清用
`soft_body_reset_forces(h)`。

##### <span class="c-func">soft_body_apply_particle_force(h, index, force)</span> / <span class="c-func">soft_body_apply_particle_impulse(h, index, impulse)</span>

只作用在某个粒子上（捏住一角抖动、局部被击穿）。

##### <span class="c-func">soft_body_mass(h) -> float</span> / <span class="c-func">soft_body_center_of_mass(h) -> tuple[float, float]</span>

软体质量与世界系质心（受力反馈、重心可视化）。

### <span class="c-class">CharacterController —— 角色控制器</span>

#### <span class="c-func">CharacterController(offset=0.02, up=(0, 1), max_slope_climb_angle≈0.785, min_slope_slide_angle≈0.523, slide=True, snap_to_ground=None, autostep=None)</span>

rapier `KinematicCharacterController`——斜坡可走、台阶可上、撞墙沿墙滑，
不用自己写一堆射线。

- :param offset: 皮肤厚度（米，缺省 0.02——离地判定容差）
- :param up: 上方向（缺省 `(0, 1)`）
- :param max_slope_climb_angle: 可攀爬的最大坡度（**弧度**，缺省 45°）
- :param min_slope_slide_angle: 开始下滑的最小坡度（**弧度**，缺省 30°）
- :param slide: 贴墙滑动（缺省 True——撞墙后沿墙滑而不是卡死）
- :param snap_to_ground: 下台阶吸附距离（米，缺省关闭；`> 0` 时下坡不腾空）
- :param autostep: 自动上台阶 `(max_height, min_width)`（米，缺省关闭）

##### <span class="c-func">move_and_slide(world, collider_handle, desired, dt=None) -> tuple[float, float, bool]</span>

用角色碰撞体的形状做扫掠解算，返回 **实际位移 + 是否着地**
`(dx, dy, grounded)`——撞墙被截断、上坡贴地、下坡吸附都在这里面。
调用方拿到位移自己写回（这样才有速度语义）：

```python
dx, dy, grounded = cc.move_and_slide(world, hero_collider, (vx * dt, vy * dt))
x, y = world.translation(hero)
world.set_next_kinematic_translation(hero, (x + dx, y + dy))
```

##### <span class="c-func">set_up(up)</span>

改上方向（重力朝上 / 侧向的关卡用）。

### <span class="c-class">RigidBodyBuilder —— 刚体 builder</span>

#### <span class="c-func">RigidBodyBuilder(kind, translation=None, rotation=None, linvel=None, angvel=None, can_sleep=True, linear_damping=None, angular_damping=None, ccd_enabled=None, lock_rotations=None)</span>

- :param kind: 刚体类型——`"dynamic"` / `"fixed"` / `"kinematic"`
- :type kind: str
- :param translation: 初始平移（米）
- :type translation: tuple[float, float] | None
- :param rotation: 初始姿态（弧度）
- :type rotation: float | None
- :param linvel: 初始线速度（米/秒）
- :type linvel: tuple[float, float] | None
- :param angvel: 初始角速度（弧度/秒）
- :type angvel: float | None
- :param can_sleep: 允许休眠（缺省 True）
- :type can_sleep: bool
- :param linear_damping: 线性阻尼（缺省 0；数值越大停得越快）
- :type linear_damping: float | None
- :param angular_damping: 角阻尼
- :type angular_damping: float | None
- :param ccd_enabled: 连续碰撞检测（高速穿墙防线）
- :type ccd_enabled: bool | None
- :param lock_rotations: 锁定旋转（不倒翁/角色胶囊）
- :type lock_rotations: bool | None

### <span class="c-class">ColliderBuilder —— 碰撞体 builder</span>

#### <span class="c-func">ColliderBuilder(kind, hx=None, hy=None, radius=None, half_height=None, ax=None, ay=None, bx=None, by=None, x1=None, y1=None, x2=None, y2=None, x3=None, y3=None, vertices=None, indices=None, border_radius=None, heights=None, scale=None, voxel_size=None, voxels=None, translation=None, friction=None, restitution=None, density=None, sensor=False, events=False, groups_memberships=None, groups_filter=None, force_events=False, force_threshold=None)</span>

- :param kind: 形状——
  `"cuboid"`（hx/hy 半尺寸，米）/ `"ball"`（radius）/
  `"capsule"`（half_height + radius，纵轴 y）/
  `"segment"`（ax ay bx by 两端点）/ `"triangle"`（x1 y1 x2 y2 x3 y3）/
  `"polyline"`（vertices + 可选 indices 边表）/
  `"trimesh"`（vertices 扁平 xy + indices 扁平三角索引）/
  `"convex_polygon"`（vertices 逆时针凸多边形）/
  `"convex_hull"`（vertices 任意点集取凸包）/
  `"round_cuboid"`（hx hy + border_radius 圆角）/
  `"heightfield"`（heights 逐列高度 + scale 单元格尺寸 (dx, dy)）/
  `"voxels"`（voxel_size 方格边长 + voxels 扁平格子坐标）
- :type kind: str
- :param vertices: 网格 / 折线顶点（扁平 `[x, y, ...]`；int / float 均收）
- :type vertices: list[float] | None
- :param indices: 三角索引（3 的倍数）/ 折线边索引（2 的倍数）
- :type indices: list[int] | None
- :param border_radius: 圆角半径（米；`round_cuboid` 用）
- :type border_radius: float | None
- :param heights: `heightfield` 逐列高度（米；≥ 2 列）
- :type heights: list[float] | None
- :param scale: `heightfield` 单元格尺寸 `(dx, dy)`（米）
- :type scale: tuple[float, float] | None
- :param translation: 相对刚体原点的偏移（米）
- :type translation: tuple[float, float] | None
- :param sensor: 传感器（只碰不撞，缺省 False）
- :type sensor: bool
- :param events: 产生碰撞事件（`drain_events` 只报开启者——触发器 /
  碰撞检测入口，缺省 False 省开销）
- :type events: bool
- :param groups_memberships: 碰撞分组——本体所属组位集（与
  `groups_filter` 同给生效；bit i = 组 i：本体只与 filter 含
  本体所属组的物体碰撞——阵营互斥/区域门禁）
- :type groups_memberships: int | None
- :param groups_filter: 可碰撞组位集
- :type groups_filter: int | None
- :param force_events: 产生冲击力事件（`drain_force_events` 产出）
- :type force_events: bool
- :param force_threshold: 力事件门槛（总力幅值超过才发）
- :type force_threshold: float | None

```{note}
[形状选型] 地形/任意静态网格用 `trimesh`（凹形也行，成本高）；
中等复杂度道具用 `convex_hull` / `convex_mesh`（凸，便宜）；圆角箱
（角色/载具外壳）用 `round_cuboid`——圆角省掉卡边，滑动更顺。
```

### <span class="c-class">SoftBodyBuilder —— 软体 builder</span>

#### <span class="c-func">SoftBodyBuilder(kind, center=None, radius=None, particles=None, half_extents=None, nx=None, ny=None, start=None, end=None, points=None, edge_frequency=None, edge_damping=None, volume_preservation=None, volume_factor=None, shape_matching=None, self_contacts=None, mass=None, particle_radius=None, linear_damping=None, gravity_scale=None, tear_strain=None)</span>

rapier 0.36 原生可变形体（粒子约束+软接触；不是刚体+弹簧拼的近似）。

- :param kind: 形状——`"disk"`（须给 radius，可选 particles 边界粒子数，
  缺省 24）/ `"grid"`（须给 half_extents，可选 nx / ny，缺省 4×4，
  三角网格）/ `"rope"`（须给 start / end，可选 particles，缺省 10）/
  `"polygon"`（须给 points 逆时针顶点列）
- :type kind: str
- :param center: disk / grid 中心（米，缺省原点）
- :type center: tuple[float, float] | None
- :param half_extents: grid 半尺寸 (hx, hy)（米）
- :type half_extents: tuple[float, float] | None
- :param points: polygon 顶点列（`[(x, y), ...]`，逆时针）
- :param edge_frequency: 全族约束自然频率（Hz，缺省 20——越大越硬）
- :type edge_frequency: float | None
- :param edge_damping: 全族阻尼比（缺省 1.0）
- :type edge_damping: float | None
- :param volume_preservation: 面积保持（闭合面内一块材料一条约束）
- :type volume_preservation: bool | None
- :param volume_factor: 目标面积倍率（`> 1` 充气——"压力 blob"）
- :type volume_factor: float | None
- :param shape_matching: 形状匹配（粒子被拉向最佳刚体位姿——果冻感）
- :type shape_matching: bool | None
- :param self_contacts: 自碰撞（压扁时表面自己顶住自己）
- :type self_contacts: bool | None
- :param mass: 每粒子质量（千克，缺省 1）
- :type mass: float | None
- :param particle_radius: 粒子半径（米，缺省按网格步长——软体的碰撞厚度）
- :type particle_radius: float | None
- :param linear_damping / gravity_scale / tear_strain: 速度衰减 / 重力
  缩放（0 = 悬浮）/ 撕裂应变（超出即断，缺省不断）

```{note}
`DebugDraw(soft_bodies=True)` 开软体元素线框（结构边 + 网格边），
`soft_stress=True` 再按载荷着色（松弛 → 受载渐变）。软体的碰撞面本身
是普通 collider，所以 `collider_shapes=True` 会同时画出它的轮廓。

运行时读数/驱动（都在 `PhysicsWorld` 上）：`soft_body_velocities` /
`set_particle_velocity` / `soft_body_particle_count` /
`soft_body_volume` / `set_soft_body_volume_factor`。
```

### <span class="c-class">DebugDraw —— 调试渲染控制面</span>

#### <span class="c-func">DebugDraw(collider_shapes=None, contacts=None, joints=None, aabbs=None, axes=None, soft_bodies=None, soft_stress=None, solver_contacts=None, pseudo_normals=None, soft_volume_contacts=None)</span>

渲染内容位集（缺省 = 形状 + 接触开）。

- :param solver_contacts: 求解器实际使用的接触约束（测穿模 / 数接触点）
- :param pseudo_normals: 伪法线（调试法线朝向 / 接触面方向）
- :param soft_volume_contacts: 软体体积接触

##### <span class="c-func">set_mode(collider_shapes=, contacts=, joints=, aabbs=, axes=, soft_bodies=, soft_stress=, solver_contacts=, pseudo_normals=, soft_volume_contacts=)</span>

运行期改渲染内容位（只更新给出的位，未给的保持不变）。

### <span class="c-class">LineSink —— 线段收集器</span>

#### <span class="c-func">LineSink()</span>

`collect()` 的落点（每帧复用零分配）。

##### <span class="c-func">line_count() -> int</span>

当前线段数（collect 后有效）。

##### <span class="c-func">is_empty() -> bool</span>

是否无线段。

##### <span class="c-func">clear()</span>

清空缓冲（保 capacity）。

### <span class="c-class">DebugLinesRenderer —— 调试线绘制器</span>

#### <span class="c-func">DebugLinesRenderer()</span>

无参构造；GPU 惰性装配——首次 draw 须已 `set_mode`。相机只有两态：
**显式 `set_mvp`** 或 **跟随引擎全局相机**（v3.1 起 `ppm` 正交兜底
退役，构造不再收参数）。

##### <span class="c-func">set_mvp(m)</span>

显式相机矩阵 = **world→画布**（脚本侧 `cam.mvp()` 域，世界原点在
视口中心）。米制 2D 场景最省事的写法是纯缩放：

```python
renderer.set_mvp(pygame.math.mat4_scale(2 * ppm / w, 2 * ppm / h, 1.0))
```

`ppm` = 像素/米，`w` / `h` = 画布尺寸。每帧自动左乘 `present_fit`
（画布→物理），letterbox / 旋转 / resize 不用自己补。

##### <span class="c-func">follow_global_camera(enable=True)</span>

切全局呈现跟随——draw 前同步引擎呈现 MVP（`present_fit ×
Camera::ndc_mvp`；会话级相机 2026-12-03 退役后即恒缺省域）。⚠️ 2D 调试线
世界坐标是米，缺省像素域下米坐标直入会小到看不见——请用 `set_mvp`
显式给米域矩阵（`game_camera_ortho(10, 8, 800, 600).mvp()`），再调
`set_mvp` 即接管。

#### <span class="c-func">t.draw_debug(renderer, sink)</span>（会话方法）

叠加绘制——t = `with screen.render()`（或 `surf.render()`）的会话
对象；排入游戏 batch 之后的叠加通道（Screen = present 收口，
Surface = flush 收口 / 画中画物理动画）。每帧一次。**相机域两段式
（2026-11-18 统一）**：显式 `set_mvp` 的矩阵 = world→画布（脚本侧
`cam.mvp()` 域），叠加通道自动左乘 `present_fit`（画布→物理）——
与主管线 write_camera_mvp / batch per-call 段同一两段组合，旋转 /
resize 全域一致不掉队。

## <span class="c-class">3D 类面</span>

与 2D 同款语义（**含 present_fit 两段组合**——显式 mvp 与 follow
分支同款左乘），差异四条：相机 = look-at 透视；调试线通道**必须带
深度附件**；rotation 收**欧拉角向量** `(rx, ry, rz)` 弧度、查询返回
**四元数** `(x, y, z, w)`；坐标同为米制 y 向上原点居中。

### <span class="c-class">PhysicsWorld3D —— 物理世界</span>

#### <span class="c-func">PhysicsWorld3D(gravity=(0, -9.81, 0), dt=1/60)</span>

方法面与 2D 同构，维度换 3：`translation(h) -> (x, y, z)`、
`rotation(h) -> (x, y, z, w)` 四元数、`set_rotation(h, (rx, ry, rz))`
欧拉角、`apply_impulse(h, (ix, iy, iz))`、`apply_torque(h, (tx, ty, tz))`、
`angvel(h) -> (wx, wy, wz)`。

下列接口与 2D **同名同语义**（只换分量）：

- 碰撞体增删：`add_collider(body, collider_builder) -> int` /
  `remove_collider(handle) -> bool`
- 刚体运行时：`apply_force` / `add_force_at_point` / `apply_torque` /
  `apply_torque_impulse` / `apply_impulse_at_point` / `reset_forces` /
  `mass` / `gravity_scale` / `set_gravity_scale` / `set_body_type` /
  `set_locked_axes` / `set_next_kinematic_translation` /
  `set_next_kinematic_rotation` / `set_ccd_enabled` / `is_ccd_enabled` /
  `set_linear_damping` / `linear_damping` / `set_angular_damping` /
  `angular_damping` / `set_can_sleep` / `can_sleep` / `sleep`
- 碰撞体运行时：`set_collider_friction` / `set_collider_restitution` /
  `set_collider_density` / `set_collider_sensor` / `is_sensor` /
  `collider_translation` / `collider_rotation(handle) -> (x, y, z, w)` /
  `collider_body` /
  `collider_aabb(handle) -> (minx, miny, minz, maxx, maxy, maxz)` /
  `set_collider_translation(handle, (x, y, z))` /
  `set_collider_rotation(handle, (rx, ry, rz))` /
  `set_collider_shape(handle, builder)`（保留句柄换形状）
- 查询族：`cast_ray(origin, dir, max_toi=None) -> (handle, 距离)` /
  `cast_ray_and_get_normal(origin, dir, max_toi=None) ->
  (handle, 距离, nx, ny, nz)` /
  `cast_ray_filtered(origin, dir, max_toi, filter)`（filter 同上，位置参数）/
  `cast_ray_voxel(origin, dir, max_toi=None) -> (handle, 距离,
  (nx, ny, nz), (i, j, k), (cx, cy, cz))`（体素专用，直接给格坐标 + 格
  中心）/
  `cast_shape(pos, vel, shape, rotation=None, max_toi=1.0) ->
  (handle, 距离, n1x, n1y, n1z)`（`shape` 给 `ColliderBuilder3D`，不消费）/
  `project_point(point, max_dist=None) -> (handle, x, y, z, 是否在内部)` /
  `intersect_point(point) -> list[int]` /
  `intersect_shape(pos, shape, rotation=None) -> list[int]`（重叠查询，不扫掠）/
  `contact_pair(h1, h2) -> [(px, py, pz, nx, ny, nz, 深度), ...]` /
  `contact_pairs()` / `contact_pairs_with(h)`（全量接触对，每项
  `(h1, h2, [接触点…])`）
- 质量属性：`center_of_mass(h) -> (x, y, z)` / `set_additional_mass(h, m)`
  （**下一步 step 才生效**）/ `recompute_mass(h)` / `dominance_group(h)` /
  `set_dominance_group(h, g)` / `set_enabled(h, on)` / `is_enabled(h)`
- 世界级：`alpha()` / `num_bodies()` / `num_colliders()` /
  `set_solver_iterations(n)` / `set_voxel(collider, i, j, k, add)`
- 事件：`drain_events()` / `drain_force_events()` /
  `set_collider_groups(handle, memberships, filter)`

#### <span class="c-func">set_linear_damping(h, damping)</span> / <span class="c-func">linear_damping(h) -> float</span>

3D 运行时改线性阻尼（建体参数 `linear_damping=` 的运行期版本，下一步
积分生效；速度按 `v·e^(-damping·t)` 衰减）。`0` = 真空/无衰减，抛射物
常配 `0.02~0.1` 模拟空气阻力，`1.0` 起落地即停。

#### <span class="c-func">set_angular_damping(h, damping)</span> / <span class="c-func">angular_damping(h) -> float</span>

3D 运行时改角阻尼（自旋衰减）——翻滚的箱子/球想让它停下靠这个
（rapier 没有滚动阻力，阻尼是自旋唯一的减速源）。

#### <span class="c-func">set_can_sleep(h, enabled)</span> / <span class="c-func">can_sleep(h) -> bool</span>

3D 运行时开关休眠，阈值语义与 2D 一致（关掉 = 线性/角休眠阈值置
`-1`，永不入睡）。上百个近静止体的场景让它们尽快入睡是省算力的主要
手段；反过来，持续受微小力的浮空体要关掉休眠，否则会原地"冻住"。

#### <span class="c-func">sleep(h)</span>

立即置休眠（3D 同语义：静物凑一批省算力，下一次受力/被碰自动唤醒）。

##### <span class="c-func">create_joint(kind, body1, body2, ...) -> int</span>

`kind` 支持 `"spring"` / `"fixed"` / `"revolute"` / `"spherical"` /
`"prismatic"` / `"rope"`；`axis` 给**自由轴方向**（三维向量，缺省
`(1, 0, 0)`——3D 的铰链必须指明绕哪根轴转）；`limits` / 马达参数同 2D。

```python
# 绕 z 轴转的门，限 0~90°
world.create_joint(kind="revolute", body1=frame, body2=door, axis=(0, 0, 1),
                   limits=(0.0, 1.5708))
```

##### <span class="c-func">create_multibody_joint(kind, body1, body2, ...) -> int</span>

`kind` 支持 `"revolute"` / `"prismatic"` / `"spherical"` / `"fixed"`；
同样收 `anchor1` / `anchor2` / `limits` / `motor_*` / `axis`。

##### <span class="c-func">关节运行时改参</span>

与 2D 同名同义，轴多三档：`axis` 收 `"lin_x"` / `"lin_y"` / `"lin_z"` /
`"ang_x"` / `"ang_y"` / `"ang_z"`（`"x"` / `"y"` / `"z"` 是平移别名）。

`joint_bodies(h)` / `joint_limits(h, axis)` / `set_joint_limits(h, axis, lo, hi)` /
`joint_motor(h, axis)` / `set_joint_motor(h, axis, target_vel=None, target_pos=None, max_force=None)` /
`set_joint_motor_model(h, axis, "force"|"acceleration")` /
`set_joint_enabled(h, on)` / `is_joint_enabled(h)` /
`num_joints()` / `num_multibody_joints()` /
`remove_joint(h)` / `remove_multibody_joint(h)`。

##### <span class="c-func">solve_ik(body, target, angle=None, max_iters=20, damping=1.0, offset=None, damp_velocity=True)</span>

3D 版雅可比 IK：`target` 是 `(x, y, z)`，`angle` 是**欧拉角向量**
`(rx, ry, rz)` 弧度（缺省只解位置——约束轴收缩到纯平移），`offset`
是该节局部系下的末端点。其余语义（位移式、当场生效、可达球约束、
限位兜底与局部极小、`damp_velocity` 归零速度、伸直初态是奇异位形）
与 2D 完全一致。

### <span class="c-class">RigidBodyBuilder3D —— 刚体 builder</span>

#### <span class="c-func">RigidBodyBuilder3D(kind, translation=None, rotation=None, linvel=None, angvel=None, can_sleep=True, linear_damping=None, angular_damping=None, ccd_enabled=None, lock_rotations=None)</span>

同 2D 形态——`rotation` 收**欧拉角向量** `(rx, ry, rz)` 弧度；
`linvel` / `angvel` 三分量。

### <span class="c-class">ColliderBuilder3D —— 碰撞体 builder</span>

#### <span class="c-func">ColliderBuilder3D(kind, hx=None, hy=None, hz=None, radius=None, half_height=None, vertices=None, indices=None, border_radius=None, heights=None, scale=None, parts=None, voxel_size=None, voxels=None, fill_mode=None, translation=None, friction=None, restitution=None, density=None, sensor=False, events=False, groups_memberships=None, groups_filter=None, force_events=False, force_threshold=None)</span>

- :param kind: 形状——`"cuboid"`（hx/hy/hz）/
  `"ball"`（radius）/ `"capsule"`（half_height + radius，纵轴 y）/
  `"capsule_x"` / `"capsule_z"`（同参，纵轴换 x / z）/
  `"cylinder"` / `"cone"`（half_height + radius）/
  `"segment"`（vertices 6 个数）/ `"triangle"`（vertices 9 个数；给
  border_radius 即圆角三角）/ `"polyline"`（vertices + 可选边表）/
  `"trimesh"`（vertices + indices）/ `"convex_hull"`（点集取凸包，可圆角）/
  `"convex_mesh"`（vertices + indices 凸网格）/
  `"round_cuboid"` / `"round_cylinder"` / `"round_cone"`（同参 +
  border_radius）/ `"heightfield"`（heights n×n + scale 单元格尺寸）/
  `"compound"`（parts = 子 builder 列表）/ `"voxels"`（voxel_size +
  扁平格子坐标）/ `"voxelized_mesh"`（trimesh 体素化，`fill_mode` =
  `"surface"` / `"flood_fill"`）
- :param vertices: 网格 / 折线 / 线段 / 三角顶点（扁平 `[x, y, z, ...]`）
- :param indices: 三角索引（3 的倍数）或折线边索引（2 的倍数）
- :param heights: `heightfield` 高度网格（行优先，长度须为 n×n）
- :param scale: `heightfield` 单元格尺寸 `(dx, dy, dz)`（dy = 高度缩放）
- :param parts: `compound` 子碰撞体——每个 builder 用 `translation` /
  `rotation` 摆位（**一次性消费**）

```python
# 复合形状：一根横杆 + 两端配重球
ColliderBuilder3D(kind="compound", parts=[
    ColliderBuilder3D("cuboid", hx=0.6, hy=0.05, hz=0.05),
    ColliderBuilder3D("ball", radius=0.15, translation=(0.6, 0, 0)),
    ColliderBuilder3D("ball", radius=0.15, translation=(-0.6, 0, 0)),
])
```

### <span class="c-class">SoftBodyBuilder3D —— 软体 builder</span>

#### <span class="c-func">SoftBodyBuilder3D(kind, center=None, radius=None, particles=None, half_extents=None, nx=None, ny=None, nz=None, origin=None, du=None, dv=None, nu=None, nv=None, start=None, end=None, vertices=None, indices=None, pinned_particles=None, edge_frequency=None, edge_damping=None, volume_preservation=None, volume_factor=None, shape_matching=None, self_contacts=None, mass=None, particle_radius=None, linear_damping=None, gravity_scale=None, tear_strain=None)</span>

- :param kind: 形状——`"cuboid"`（center + half_extents + nx/ny/nz，
  缺省 3×3×3 四面体网格）/ `"cloth"`（origin + du + dv + nu/nv，缺省
  8×8 布）/ `"sphere"`（center + radius + particles 细分级别，缺省 2）/
  `"rope"`（start + end + particles，缺省 10）/ `"polygon"` /
  `"polyline"`（vertices + 可选边表）/ `"volumetric"`（闭合网格
  vertices + indices，`particles` = 单元边长米——填成实体软体）/
  `"trimesh"`（表面网格）
- :param pinned_particles: 钉住不动的粒子下标（悬挂点）
- 其余材质参数（`edge_frequency` / `volume_*` / `shape_matching` /
  `self_contacts` / `mass` / `particle_radius` / `linear_damping` /
  `gravity_scale` / `tear_strain`）与 2D 同义

```{note}
3D 软体 `soft_body_particles` 返回平铺 xyz 的 `Array`，`soft_body_cells` 返回平铺
**四面体** `i,j,k,l`，`soft_body_edges` 返回 `i,j`（都是 u32 `Array`）；`insert_soft_body`
/ `remove_soft_body` / `set_particle_position` / `set_particle_velocity` /
`soft_body_particle_count` / `soft_body_velocities` / `soft_body_volume` /
`set_soft_body_volume_factor` 与 2D 同名。只有体积软体（`volumetric` /
`cuboid`）才有意义的 `soft_body_volume()`——纯表面网格（`trimesh`）包
不出体积。

运行时还有：`set_particle_pinned` / `particle_is_pinned` /
`set_particle_kinematic_target` / `soft_body_apply_force` /
`soft_body_apply_particle_force` / `soft_body_apply_impulse` /
`soft_body_apply_particle_impulse` / `soft_body_reset_forces` /
`soft_body_mass` / `soft_body_center_of_mass`（语义同 2D，只换三分量）。
```

```python
cloth = world.insert_soft_body(
    SoftBodyBuilder3D(kind="cloth", origin=(-1, 2, 0), du=(0.05, 0, 0),
                      dv=(0, 0, 0.05), nu=10, nv=10,
                      pinned_particles=[0, 9]))   # 两角钉住 = 挂布
world.step_frame(1 / 60)
print(world.soft_body_particles(cloth).len() // 3, world.soft_body_volume(cloth))
```

### <span class="c-class">CharacterController3D —— 角色控制器</span>

与 2D `CharacterController` 同参同义，只多一维：`up` 缺省 `(0, 1, 0)`，
`move_and_slide(world, collider_handle, (dx, dy, dz), dt=None) ->
(dx, dy, dz, grounded)`。

### <span class="c-class">DebugDraw3D —— 调试渲染控制面</span>

#### <span class="c-func">DebugDraw3D(collider_shapes=None, contacts=None, joints=None, aabbs=None, axes=None, soft_bodies=None, soft_stress=None, solver_contacts=None, pseudo_normals=None, soft_volume_contacts=None)</span>

内容位集构造期定格（缺省 = 形状 + 接触开）；语义与 2D `DebugDraw` 一致。

### <span class="c-class">LineSink3D —— 线段收集器</span>

#### <span class="c-func">LineSink3D()</span>

方法同 2D：`line_count()` / `is_empty()` / `clear()`。

### <span class="c-class">DebugLinesRenderer3D —— 调试线绘制器</span>

#### <span class="c-func">DebugLinesRenderer3D(eye=(0, 6, 14), target=(0, 0, 0), fov=1.0)</span>

look-at 透视相机（`fov` = 垂直视场角**弧度**，1.0 ≈ 57°）。

##### <span class="c-func">set_camera_lookat(eye, target, fov)</span>

改机位（下次 draw 生效；视口宽高比自动跟随）——同时解除全局跟随。

##### <span class="c-func">follow_global_camera(enable=True)</span>

切全局相机跟随（再调 `set_camera_lookat` 解除）。

#### <span class="c-func">t.draw_debug_3d(renderer, sink)</span>（会话方法）

3D 叠加绘制——**带深度通道**（Depth24Plus 硬契约）。Surface 变体
须以 `depth_buffer=True` 创建离屏面（无深度面报错并指路）。

## <span class="c-class">FluidWorld —— 流体世界（salva SPH，2026-11-17 fluid feature）</span>

```{warning}
⚠️ feature `fluid` 门控（`--features fluid`——依赖 salva3d 0.11 +
rapier3d 0.36.1 版本精确匹配）。rapier 刚体耦合已落地（第三批，
2026-11-18：`step(dt, solid)` ColliderCouplingSet 边界化——力回传对
非动态刚体由 salva 自动关闭）。
```

粒子流体世界（salva DFSPH 压力求解器——体积守恒旗舰求解器；
流体默认挂 XSPH 粘性——粒子速度向邻居均值收敛，蜂蜜状成团流动观感，
系数 fluid 2.0 / boundary 1.0，>3 会与压力求解冲突勿超）。
`pygame_physics.scheduler_status()` / `scheduler_enable(name, on)` 为
总调度器运行时开关（关闭 = step 直返暂停推进，世界对象生命周期不变）。

#### <span class="c-func">FluidWorld(particle_radius=0.2, smoothing_factor=2.0, density0=1000.0)</span>

构造（DFSPH 求解器固定；SPH 核半径 = radius × smoothing_factor × 2）。

#### <span class="c-func">add_fluid_cuboid(corner, dims, spacing=None) -> int</span>

cuboid 均匀网格采样流体（spacing 缺省 = 2×粒子半径）。返回 py 句柄。

#### <span class="c-func">add_boundary_cuboid(corner, dims, spacing=None) -> int</span>

容器边界粒子（**体填充**——静态零速；多层实心墙优于单层壳，但仍是
压力求解式拦截）。⚠️ **边界定约（2026-11-18 系统实测）**：salva 0.11
无独立边界斥力（拦截全靠压力求解），本口边界在落体 + 摊开流场景
**全部穿透**（壳/体/加密采样、DFSPH/IISPH、粒子规模/尺度均无关）——
冲击场景一律走 `step(dt, solid)` 耦合边界（DC 投影硬拦截）。

#### <span class="c-func">step(dt, solid=None)</span>

DFSPH 步进（调度器 fluid 关闭 = 直返）。**solid 给定 = rapier 耦合
步进**：solid 世界全部 collider 增量注册为 salva 边界（ColliderSampling
::DynamicContactSampling 硬投影——侵入粒子每步推出表面 + 法向速度
消除；旋转 collider 每步按位姿重采样，斜面等旋转静态刚体开箱即用；
非动态刚体力回传由 salva 自动关闭；任意 collider 形状支持）。
**这是冲击场景的唯一稳定边界**（见 `add_boundary_cuboid`）。

#### <span class="c-func">fluid_particles(handle) -> (positions, velocities)</span>

粒子出口（平面化 [x,y,z,...] × 2 列表——instanced 球渲染供数）。

#### <span class="c-func">fluid_particle_count(handle) -> int</span>

粒子数（渲染 instance 数基准）。

#### <span class="c-func">set_gravity(x, y, z) / particle_radius() / boundary_count()</span>

重力 / 粒子半径 / 边界数诊断。

**调度器**：`pygame_physics.scheduler_status()` 快照 +
`scheduler_enable(name, on)` 运行时开关（"solid"/"fluid"——关闭 =
step 直返暂停推进，世界对象生命周期不变；未编译子系统报错）。

样张：`fluid_test.py`（**静态刚体×流体碰撞**——rapier 斜面+大地面
DC 耦合、水柱滑落摊开 + instanced icosphere 球渲染（渲染半径
1.4×粒子半径——视觉重叠连贯表面）+ T solid 线框对齐检查 + 空格注水
+ G 调度器切换；9 项断言含未穿地/滑落交互/静置衰减）。

## <span class="c-class">FluidWorld2D —— 流体世界 2D（salva2d SPH，2026-11-18 fluid2d feature）</span>

```{warning}
⚠️ feature `fluid2d` 门控（`--features fluid2d`——salva2d 0.11 与
salva3d 0.11 为 crates.io 两个独立 crate，同一 src 的 dim2/dim3 编
译形态，API 同代同型；rapier2d 0.36.1 已在 lock 零新增）。`fluid3d`
为 `fluid` 的轴语义正名别名（两者同义，逐步退役）；physics2d/3d 即
刚体轴不另设别名。
```

2D 粒子流体世界——与 FluidWorld（3D）**API 全同型**，仅维度差异
（gravity 二元 / corner+dims 二元 / 粒子出口 [x,y,...]）。耦合走
`physics2d` 刚体轴（`step(dt, solid)` 的 solid 收 `PhysicsWorld`）。
XSPH 粘性默认挂载（fluid 2.0 / boundary 1.0）、DC 投影耦合边界（同下）
同 3D（冲击场景一律走耦合）。

#### <span class="c-func">FluidWorld2D(particle_radius=0.2, smoothing_factor=2.0)</span>

构造（DFSPH 求解器固定；SPH 核半径 = radius × smoothing_factor × 2）。

#### <span class="c-func">add_fluid_cuboid(corner, dims, spacing=None) -> int</span>

矩形均匀网格采样流体（corner/dims 二元 `(x, y)`；spacing 缺省 =
2×粒子半径）。返回 py 句柄。

#### <span class="c-func">add_boundary_cuboid(corner, dims, spacing=None) -> int</span>

容器边界粒子（体填充）。⚠️ 同 3D 边界行为：冲击场景一律走
`step(dt, solid)` 耦合。

#### <span class="c-func">step(dt, solid=None)</span>

DFSPH 步进（调度器 fluid 关闭 = 直返）。solid 给定 = rapier 2D 耦合
（DC 硬投影 + 旋转 collider 位姿重采样 + 非动态刚体力回传自动关）。

#### <span class="c-func">fluid_particles / fluid_particle_count / set_gravity / particle_radius / boundary_count</span>

同 3D 语义（粒子出口 [x,y,...] 平面化）。

样张：`fluid2d_test.py`（**2D 静态刚体×流体碰撞**——rapier 2D 斜面
+大地面 DC 耦合 + instanced quad 片元圆判渲染（2D 粒子 debug 渲染）
+ `game_camera_ortho` 正交相机 + T 键 2D solid 线框（DebugLinesRenderer
`set_mvp(cam.mvp())` 与主管线同矩阵 + draw_debug 会话级形态）；
9 项断言 SUMMARY PASS）。
