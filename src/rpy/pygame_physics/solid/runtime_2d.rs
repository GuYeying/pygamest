//! pygame.rapier —— rapier-starfish-debug 原生风格绑定面（2D v1，2026-10-24）。
//!
//! 接口风格定约：**第三方库等价物，不 pygame 化**——类型/方法名与
//! rapier-starfish-debug（rapier 0.36 词汇）一致，Rust 侧文档直接适用；
//! Python 难度控制 = builder 配置全走构造 kwargs（RP 链式返回 self 的
//! 成本 > 收益，v1 不做链式——原生 `RigidBodyBuilder::dynamic().translation(..)`
//! 的链式位在这里是 `RigidBodyBuilder("dynamic", translation=..)`）。
//!
//! 帧序定约（对齐 rapier-starfish-debug 设计文档 §6）：
//! `event 泵 → step_frame(dt) → collect → 游戏会话绘制 →
//! renderer.draw(sink)（叠加通道）→ flip`。**叠加绘制必须在 render 会话
//! 之后、flip 之前**（提交序 = 画家序；放会话内会被游戏 batch 覆盖）。
//!
//! 坐标契约：物理世界 = 米制、y 向上、原点在视口中心（ortho 相机，
//! `set_camera(ppm)` 调缩放）——与 pygame 像素坐标（y 向下、左上原点）
//! **不同系**，调试线独立成景显示。
//!
//! 惯例提醒（rapier 行为，非 bug）：默认 `sleep_color_multiplier` 把静止
//! 体画暗（亮度 ×0.2）——"物体不动就变暗消失"是 rapier 状态编码。
//!
//! 结构体声明 + `#[pyclass] impl` 块在 `mods/rapier.rs` 的 pymodule
//! 树内（RP 宏要求 struct 与方法收集块同宿；批次 43 拆分定约），
//! 本文件 = 会话实现本体（pyegui 同构：运行时 + draw_debug 排程）。

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Arc;

use crate::rpy::pygame::render::render::PyArray;

use rapier_starfish_debug::dim2::debug::render::DebugLinesRenderer as SfDebugLinesRenderer;
use rapier_starfish_debug::dim2::debug::{collect as sf_collect, DebugDraw as SfDebugDraw,
    LineSink as SfLineSink};
use rapier_starfish_debug::dim2::prelude::{
    ChannelEventCollector, Collider as SfCollider2,
    ColliderBuilder as SfColliderBuilder, ColliderHandle,
    CollisionEvent, ContactForceEvent, DebugRenderMode, QueryFilter, Ray as SfRay,
    IVector as SfIVector2, ActiveEvents as SfActiveEvents, Group as SfGroup,
    FixedJointBuilder as SfFixedJointBuilder,
    ImpulseJointHandle, InteractionGroups, InteractionTestMode,
    InverseKinematicsOption as SfInverseKinematicsOption, JointAxesMask as SfJointAxesMask,
    MultibodyJointHandle,
    Pose as SfPose, DVector as SfDVector, Vector,
    PrismaticJointBuilder as SfPrismaticJointBuilder,
    RevoluteJointBuilder as SfRevoluteJointBuilder,
    RigidBodyBuilder as SfRigidBodyBuilder, RigidBodyActivation as SfRigidBodyActivation,
    RigidBodyHandle,
    RopeJointBuilder as SfRopeJointBuilder,
    SoftBodyBuilder as SfSoftBodyBuilder, SoftBodyHandle,
    SpringCoefficients as SfSpringCoefficients,
    SpringJointBuilder as SfSpringJointBuilder2,
};
use rapier_starfish_debug::dim2::world::PhysicsWorld as SfPhysicsWorld;
use rustpython_derive::{FromArgs, pyclass};
use rustpython_vm::convert::ToPyObject;
use rustpython_vm::function::{ArgIntoFloat, OptionalOption};
use rustpython_vm::types::Constructor;
use rustpython_vm::{PyObjectRef, Py, PyRef, PyResult, VirtualMachine, builtins::PyType};

use crate::rpy::args::SfFPoint;
use crate::rpy::pygame_physics::{
    PyCharacterController, PyColliderBuilder, PyDebugDraw, PyDebugLinesRenderer, PyLineSink,
    PyPhysicsWorld, PyRigidBodyBuilder, PySoftBodyBuilder,
};

// ── handle 打包（(generation, index) → 不透明 u64；Python 侧当黑盒 int）──

fn pack_body(h: RigidBodyHandle) -> u64 {
    let (index, generation) = h.into_raw_parts();
    ((generation as u64) << 32) | index as u64
}

fn unpack_body(v: u64) -> RigidBodyHandle {
    RigidBodyHandle::from_raw_parts(v as u32, (v >> 32) as u32)
}

fn pack_collider(h: ColliderHandle) -> u64 {
    let (index, generation) = h.into_raw_parts();
    ((generation as u64) << 32) | index as u64
}

fn unpack_collider(v: u64) -> ColliderHandle {
    ColliderHandle::from_raw_parts(v as u32, (v >> 32) as u32)
}

fn pack_joint(h: ImpulseJointHandle) -> u64 {
    let (index, generation) = h.into_raw_parts();
    ((generation as u64) << 32) | index as u64
}

fn unpack_joint(v: u64) -> ImpulseJointHandle {
    ImpulseJointHandle::from_raw_parts(v as u32, (v >> 32) as u32)
}

fn pack_soft_body(h: SoftBodyHandle) -> u64 {
    let (index, generation) = h.into_raw_parts();
    ((generation as u64) << 32) | index as u64
}

fn unpack_soft_body(v: u64) -> SoftBodyHandle {
    SoftBodyHandle::from_raw_parts(v as u32, (v >> 32) as u32)
}

fn pack_multibody_joint(h: MultibodyJointHandle) -> u64 {
    let (index, generation) = h.into_raw_parts();
    ((generation as u64) << 32) | index as u64
}

fn unpack_multibody_joint(v: u64) -> MultibodyJointHandle {
    MultibodyJointHandle::from_raw_parts(v as u32, (v >> 32) as u32)
}

/// IK 位移按关节限位夹紧（**rapier 的 multibody IK 完全不看 limits**：
/// 远目标会把广义坐标推过限位且逐帧无限累积——物理步的限位约束再把关节
/// 猛拽回来，表现就是"够不到目标时疯狂旋转、目标拉近也恢复不了"。此处把
/// 每个自由度的位移裁到 `[min, max]`，IK 解出的姿态永远合法）。
///
/// 同时做**主动集**标记：某个自由度这一解要往限位外走，就把它记进
/// `blocked`（下一轮重解时该节冻结），否则三个关节一起顶死在限位角落，
/// 目标拉近后也解不出来（只会原地卡住）。
///
/// 返回是否新增了被限位拦下的自由度（调用方据此决定要不要重解）。
fn clamp_ik_disp_to_limits(
    mb: &rapier_starfish_debug::dim2::prelude::Multibody,
    branch: &[usize],
    disp: &mut [f32],
    blocked: &mut [bool],
) -> bool {
    let mut hit = false;
    for id in branch {
        let Some(link) = mb.link(*id) else { continue };
        let joint = &link.joint;
        let locked = joint.data.locked_axes.bits();
        let limited = joint.data.limit_axes.bits();
        let coords = joint.coords();
        let mut k = 0usize; // 自由自由度序号（坐标轴 → 广义坐标列）
        for axis in 0..3 {
            let bit = 1u8 << axis;
            if locked & bit != 0 {
                continue;
            }
            if limited & bit != 0 {
                let lim = joint.data.limits[axis];
                let q = coords[axis];
                let i = link.assembly_id() + k;
                let want = q + disp[i];
                if (disp[i] > 0.0 && want > lim.max) || (disp[i] < 0.0 && want < lim.min) {
                    if !blocked[*id] {
                        blocked[*id] = true;
                        hit = true;
                    }
                }
                disp[i] = want.clamp(lim.min, lim.max) - q;
            }
            k += 1;
        }
    }
    hit
}

/// 链根锚点 + 可达半径（伸直时的最大伸距）。
///
/// 半径按"各节关节锚点间距 + 末端 offset"累加：关节锚点用子体位姿乘
/// `local_frame2` 得到世界位置；`local_frame1` 与上一节 `local_frame2`
/// 都表达在同一个刚体（上一节）坐标系里，差值就是该节的杆长。
///
/// 用途：IK 目标超出此半径时按方向等比拉回。rapier 的 DLS 对"够不到
/// 的目标"没有任何保护，只会一路把关节角推到限位——距离约束在**输入
/// 侧**就把目标改成够得到的点，比事后夹限位更早生效。
fn chain_root_and_reach(
    mb: &rapier_starfish_debug::dim2::prelude::Multibody,
    branch: &[usize],
    offset: Vector,
) -> (Vector, f32) {
    let mut root = Vector::ZERO;
    let mut reach = 0.0f32;
    let mut prev_f2: Option<Vector> = None;
    for (i, id) in branch.iter().enumerate() {
        let Some(link) = mb.link(*id) else { continue };
        let f1 = link.joint.data.local_frame1.translation;
        let f2 = link.joint.data.local_frame2.translation;
        if i == 0 {
            root = link.local_to_world() * f2;
        } else if let Some(p) = prev_f2 {
            reach += (f1 - p).length();
        }
        prev_f2 = Some(f2);
    }
    if let Some(p) = prev_f2 {
        reach += (offset - p).length();
    }
    (root, reach)
}

/// 把 IK 目标拉进以链根为心、`半径 × 0.98` 的可达球内（方向不变）。
fn clamp_target_to_reach(target: Vector, root: Vector, reach: f32) -> Vector {
    const MARGIN: f32 = 0.98;
    if reach <= 0.0 {
        return target;
    }
    let d = target - root;
    let len = d.length();
    let max = reach * MARGIN;
    if len <= max || len <= f32::EPSILON {
        target
    } else {
        root + d * (max / len)
    }
}

/// 轴名 → JointAxis（关节运行时改限位/马达用；2D 只有 x/y 平移 + x 转角）
fn joint_axis_2d(
    name: &str,
    vm: &VirtualMachine,
) -> PyResult<rapier_starfish_debug::dim2::prelude::JointAxis> {
    use rapier_starfish_debug::dim2::prelude::JointAxis as A;
    Ok(match name {
        "lin_x" | "x" => A::LinX,
        "lin_y" | "y" => A::LinY,
        "ang_x" | "ang" | "angle" => A::AngX,
        other => {
            return Err(vm.new_value_error(format!(
                "axis 须为 'lin_x' / 'lin_y' / 'ang_x'，实际 {other:?}"
            )))
        }
    })
}

/// Python 数字列（int / float 均收）→ f32 列
fn flat_floats(v: &[PyObjectRef], vm: &VirtualMachine) -> PyResult<Vec<f32>> {    v.iter()
        .map(|o| {
            <ArgIntoFloat as rustpython_vm::TryFromObject>::try_from_object(vm, o.clone())
                .map(|a| a.into_float() as f32)
        })
        .collect()
}

/// 扁平 [x,y, ...] → 顶点列（长度须为偶数）
fn flat_vertices_2d(v: &[PyObjectRef], vm: &VirtualMachine) -> PyResult<Vec<Vector>> {
    if v.len() % 2 != 0 {
        return Err(vm.new_value_error("vertices 长度须为 2 的倍数（扁平 x,y）"));
    }
    let f = flat_floats(v, vm)?;
    Ok(f.chunks_exact(2)
        .map(|c| Vector::new(c[0], c[1]))
        .collect())
}

// ── 收参结构体（构造 kwargs）────────────────────────────────────

/// PhysicsWorld(gravity=(0, -9.81), dt=1/60)
#[derive(FromArgs)]
pub(crate) struct PhysicsWorldArgs {
    /// 重力（米/秒²；y 向上为正）
    #[pyarg(any, optional)]
    pub(crate) gravity: Option<SfFPoint>,
    /// 固定步长（秒；缺省 1/60）
    #[pyarg(any, optional)]
    pub(crate) dt: Option<ArgIntoFloat>,
}

impl Constructor for PyPhysicsWorld {
    type Args = PhysicsWorldArgs;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        _vm: &VirtualMachine,
    ) -> PyResult<Self> {
        let g = args.gravity.unwrap_or(SfFPoint(0.0, -9.81));
        let mut world = SfPhysicsWorld::new([g.0, g.1]);
        if let Some(dt) = args.dt {
            world.set_dt(dt.into_float() as f32);
        }
        // 碰撞事件通道（step_frame 恒经 collector 步进——触发力/撕裂事件
        // 的 sender 无接收端即静默丢弃）
        let (tx, rx) = std::sync::mpsc::channel();
        let (ftx, frx) = std::sync::mpsc::channel();
        let (_ttx, _trx) = std::sync::mpsc::channel();
        let collector = ChannelEventCollector::new(tx, ftx, _ttx);
        Ok(Self {
            inner: Rc::new(RefCell::new(world)),
            events_rx: RefCell::new(rx),
            force_rx: RefCell::new(frx),
            collector: RefCell::new(collector),
        })
    }
}

/// RigidBodyBuilder(kind="dynamic"|"fixed"|"kinematic", translation=,
///                  rotation=弧度, linvel=, angvel=, can_sleep=True,
///                  linear_damping=, angular_damping=, ccd_enabled=,
///                  lock_rotations=)
#[derive(FromArgs)]
pub(crate) struct RigidBodyBuilderArgs {
    #[pyarg(any)]
    pub(crate) kind: String,
    #[pyarg(any, optional)]
    pub(crate) translation: Option<SfFPoint>,
    /// 弧度（rapier 原生单位）
    #[pyarg(any, optional)]
    pub(crate) rotation: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) linvel: Option<SfFPoint>,
    #[pyarg(any, optional)]
    pub(crate) angvel: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) can_sleep: Option<bool>,
    /// 线性阻尼（缺省 0；数值越大停得越快）
    #[pyarg(any, optional)]
    pub(crate) linear_damping: Option<ArgIntoFloat>,
    /// 角阻尼
    #[pyarg(any, optional)]
    pub(crate) angular_damping: Option<ArgIntoFloat>,
    /// 连续碰撞检测（高速穿墙防线）
    #[pyarg(any, optional)]
    pub(crate) ccd_enabled: Option<bool>,
    /// 锁定旋转（不倒翁/角色胶囊）
    #[pyarg(any, optional)]
    pub(crate) lock_rotations: Option<bool>,
}

impl Constructor for PyRigidBodyBuilder {
    type Args = RigidBodyBuilderArgs;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        vm: &VirtualMachine,
    ) -> PyResult<Self> {
        let mut b = match args.kind.as_str() {
            "dynamic" => SfRigidBodyBuilder::dynamic(),
            "fixed" => SfRigidBodyBuilder::fixed(),
            "kinematic" => SfRigidBodyBuilder::kinematic_velocity_based(),
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'dynamic' / 'fixed' / 'kinematic'，实际 {other:?}"
                )))
            }
        };
        if let Some(t) = args.translation {
            b = b.translation([t.0, t.1].into());
        }
        if let Some(r) = args.rotation {
            b = b.rotation(r.into_float() as f32);
        }
        if let Some(v) = args.linvel {
            b = b.linvel([v.0, v.1].into());
        }
        if let Some(w) = args.angvel {
            b = b.angvel(w.into_float() as f32);
        }
        b = b.can_sleep(args.can_sleep.unwrap_or(true));
        if let Some(v) = args.linear_damping {
            b = b.linear_damping(v.into_float() as f32);
        }
        if let Some(v) = args.angular_damping {
            b = b.angular_damping(v.into_float() as f32);
        }
        if let Some(v) = args.ccd_enabled {
            b = b.ccd_enabled(v);
        }
        if args.lock_rotations.unwrap_or(false) {
            b = b.lock_rotations();
        }
        Ok(Self {
            builder: RefCell::new(Some(b)),
        })
    }
}

/// ColliderBuilder(kind="cuboid"|"ball"|"capsule"|"segment"|"triangle",
///                 半尺寸/半径/端点坐标, friction=, restitution=, density=,
///                 sensor=, translation=, events=,
///                 groups_memberships=+groups_filter=, force_events=,
///                 force_threshold=)
#[derive(FromArgs)]
pub(crate) struct ColliderBuilderArgs {
    /// "cuboid"（hx/hy 半尺寸）/ "ball"（radius）/ "capsule"（half_height
    /// + radius，纵轴 y）/ "segment"（ax ay bx by）/ "triangle"（六坐标）/
    /// "voxels"（voxel_size 方格边长 + voxels 扁平格子坐标）/
    /// "polyline"（vertices + indices）/ "trimesh"（vertices + indices）/
    /// "convex_polygon"（vertices 逆时针凸多边形）/ "convex_hull"
    /// （vertices 任意点集取凸包）/ "round_cuboid"（hx hy + border_radius）/
    /// "heightfield"（heights 逐列高度 + scale 单元格尺寸）
    #[pyarg(any)]
    pub(crate) kind: String,
    /// 体素方格边长（米；"voxels" 用）
    #[pyarg(any, optional)]
    pub(crate) voxel_size: Option<ArgIntoFloat>,
    /// 体素格子坐标（扁平 [i,j, ...]，长度须为 2 的倍数；"voxels" 用）
    #[pyarg(any, optional)]
    pub(crate) voxels: Option<Vec<i32>>,
    #[pyarg(any, optional)]
    pub(crate) hx: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) hy: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) radius: Option<ArgIntoFloat>,
    /// capsule 半高（总长 = 2×half_height + 2×radius，纵轴 y）
    #[pyarg(any, optional)]
    pub(crate) half_height: Option<ArgIntoFloat>,
    /// segment / triangle 端点坐标
    #[pyarg(any, optional)]
    pub(crate) ax: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) ay: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) bx: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) by: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) x1: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) y1: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) x2: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) y2: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) x3: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) y3: Option<ArgIntoFloat>,
    /// 网格/折线顶点（扁平 [x,y, ...]，米；"polyline"/"trimesh"/
    /// "convex_polygon"/"convex_hull" 用）
    #[pyarg(any, optional)]
    pub(crate) vertices: Option<Vec<PyObjectRef>>,
    /// 三角索引（扁平 [i0,i1,i2, ...]，长度须为 3 的倍数；"trimesh" 用）
    /// / 折线索引（扁平 [i0,i1, ...]，长度须为 2 的倍数；"polyline" 可选）
    #[pyarg(any, optional)]
    pub(crate) indices: Option<Vec<u32>>,
    /// 圆角半径（米；"round_cuboid" 用）
    #[pyarg(any, optional)]
    pub(crate) border_radius: Option<ArgIntoFloat>,
    /// heightfield 逐列高度（米；长度 = 单元格数，沿局部 x 排布）
    #[pyarg(any, optional)]
    pub(crate) heights: Option<Vec<PyObjectRef>>,
    /// heightfield 单元格尺寸 (dx, dy)（米）
    #[pyarg(any, optional)]
    pub(crate) scale: Option<SfFPoint>,
    /// 相对刚体原点的偏移（米）
    #[pyarg(any, optional)]
    pub(crate) translation: Option<SfFPoint>,
    #[pyarg(any, optional)]
    pub(crate) friction: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) restitution: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) density: Option<ArgIntoFloat>,
    /// 传感器（只碰不撞，缺省 false）
    #[pyarg(any, optional)]
    pub(crate) sensor: Option<bool>,
    /// 产生碰撞事件（drain_events 只报开启者——触发器/碰撞检测入口，
    /// 缺省 false 省开销）
    #[pyarg(any, optional)]
    pub(crate) events: Option<bool>,
    /// 碰撞分组（两者同给生效）：memberships = 本体所属组位集，
    /// filter = 可碰撞组位集（bit i = 组 i；组 i 物体只与
    /// filter 含组 i 的物体碰撞——位掩码语义）
    #[pyarg(any, optional)]
    pub(crate) groups_memberships: Option<u32>,
    #[pyarg(any, optional)]
    pub(crate) groups_filter: Option<u32>,
    /// 冲击力事件（drain_force_events 产出——撞击力度门槛检测）
    #[pyarg(any, optional)]
    pub(crate) force_events: Option<bool>,
    /// 力事件门槛（总力幅值超过才发事件；缺省用 rapier 默认）
    #[pyarg(any, optional)]
    pub(crate) force_threshold: Option<ArgIntoFloat>,
}

/// create_joint(kind="spring"|"fixed"|"revolute"|"prismatic"|"rope", ...) 收参
#[derive(FromArgs)]
pub(crate) struct CreateJointArgs {
    /// "spring" 弹簧 / "fixed" 焊接 / "revolute" 转动铰 /
    /// "prismatic" 滑动导轨 / "rope" 绳索（只拉不推）
    #[pyarg(any)]
    pub(crate) kind: String,
    #[pyarg(any)]
    pub(crate) body1: u64,
    #[pyarg(any)]
    pub(crate) body2: u64,
    /// 弹簧自然长（米；> 0——上游断言防线；"spring" 必填）
    #[pyarg(any, optional)]
    pub(crate) rest_length: Option<ArgIntoFloat>,
    /// 刚度（"spring" 必填）
    #[pyarg(any, optional)]
    pub(crate) stiffness: Option<ArgIntoFloat>,
    /// 阻尼（"spring" 必填）
    #[pyarg(any, optional)]
    pub(crate) damping: Option<ArgIntoFloat>,
    /// 体 1 局部系锚点（缺省质心）
    #[pyarg(any, optional)]
    pub(crate) anchor1: Option<SfFPoint>,
    /// 体 2 局部系锚点（缺省质心）
    #[pyarg(any, optional)]
    pub(crate) anchor2: Option<SfFPoint>,
    /// 两体间碰撞是否保留（缺省 false——互连体在铰点处互相顶开只是抖动）
    #[pyarg(any, optional)]
    pub(crate) contacts_enabled: Option<bool>,
    /// 绳索最大长（米；"rope" 必填）
    #[pyarg(any, optional)]
    pub(crate) max_distance: Option<ArgIntoFloat>,
    /// 自由轴上的行程限位 (lo, hi)（弧度制用于 revolute，米用于
    /// prismatic / rope；缺省不限）
    #[pyarg(any, optional)]
    pub(crate) limits: Option<SfFPoint>,
    /// 马达目标速度（revolute 弧度/秒，prismatic 米/秒；给了即开速度马达）
    #[pyarg(any, optional)]
    pub(crate) motor_velocity: Option<ArgIntoFloat>,
    /// 马达最大力（缺省 1000——太小推不动，太大过冲）
    #[pyarg(any, optional)]
    pub(crate) motor_max_force: Option<ArgIntoFloat>,
    /// 马达阻尼系数（缺省 1.0）
    #[pyarg(any, optional)]
    pub(crate) motor_factor: Option<ArgIntoFloat>,
    /// 导轨轴（prismatic 用，体 1 局部系；缺省 (1, 0)）
    #[pyarg(any, optional)]
    pub(crate) axis: Option<SfFPoint>,
}

/// create_multibody_joint(kind, body1=, body2=, anchor1=, anchor2=) 收参
/// （kind = "revolute" / "prismatic" / "fixed"——多体链关节，IK 的前提）
#[derive(FromArgs)]
pub(crate) struct CreateMultibodyJointArgs {
    /// 关节种类："revolute"（单轴转动铰）/ "prismatic"（滑动导轨）/
    /// "fixed"（刚性焊接）
    #[pyarg(any)]
    pub(crate) kind: String,
    /// 链上的父体（链根须是 fixed 刚体）
    #[pyarg(any)]
    pub(crate) body1: u64,
    /// 链上的子体
    #[pyarg(any)]
    pub(crate) body2: u64,
    /// 父体局部系锚点（缺省质心）
    #[pyarg(any, optional)]
    pub(crate) anchor1: Option<SfFPoint>,
    /// 子体局部系锚点（缺省质心）
    #[pyarg(any, optional)]
    pub(crate) anchor2: Option<SfFPoint>,
    /// 两体间碰撞是否保留（缺省 false——相邻节在铰点处互相顶开只是抖动）
    #[pyarg(any, optional)]
    pub(crate) contacts_enabled: Option<bool>,
    /// 自由轴上的行程限位 (lo, hi)（弧度 / 米；缺省不限）
    #[pyarg(any, optional)]
    pub(crate) limits: Option<SfFPoint>,
    /// 马达目标速度（给即开速度马达——多体链驱动轮/履带）
    #[pyarg(any, optional)]
    pub(crate) motor_velocity: Option<ArgIntoFloat>,
    /// 马达最大力（缺省 1000）
    #[pyarg(any, optional)]
    pub(crate) motor_max_force: Option<ArgIntoFloat>,
    /// 马达阻尼系数（缺省 1.0）
    #[pyarg(any, optional)]
    pub(crate) motor_factor: Option<ArgIntoFloat>,
    /// 导轨轴（prismatic 用；缺省 (1, 0)）
    #[pyarg(any, optional)]
    pub(crate) axis: Option<SfFPoint>,
}

/// solve_ik(body=, target=, angle=, max_iters=, damping=) 收参
#[derive(FromArgs)]
pub(crate) struct SolveIkArgs {
    /// 链上任意一个刚体（通常取末端；按它所在的多体链求解）
    #[pyarg(any)]
    pub(crate) body: u64,
    /// 目标位置（米，世界系）
    #[pyarg(any)]
    pub(crate) target: SfFPoint,
    /// 目标朝向（弧度；缺省保持末端当前朝向——只追位置）
    #[pyarg(any, optional)]
    pub(crate) angle: Option<ArgIntoFloat>,
    /// 迭代上限（缺省 10）
    #[pyarg(any, optional)]
    pub(crate) max_iters: Option<u32>,
    /// 阻尼（缺省 1.0；小则快但可能过冲，大则稳但收敛慢）
    #[pyarg(any, optional)]
    pub(crate) damping: Option<ArgIntoFloat>,
    /// 末端局部点（米，刚体自系；缺省 (0,0) = 刚体原点）——让这个点落在
    /// target 上，而不是刚体中心（机械臂通常给指尖 `(半长, 0)`）
    #[pyarg(any, optional)]
    pub(crate) offset: Option<SfFPoint>,
    /// 解完把该链的关节速度归零（缺省 true）——IK 是位置控制，
    /// 不归零则重力速度逐帧累积，整条臂会持续下垂
    #[pyarg(any, optional)]
    pub(crate) damp_velocity: Option<bool>,
}

impl Constructor for PyColliderBuilder {
    type Args = ColliderBuilderArgs;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        vm: &VirtualMachine,
    ) -> PyResult<Self> {
        let mut c = match args.kind.as_str() {
            "cuboid" => {
                let (Some(hx), Some(hy)) = (args.hx, args.hy) else {
                    return Err(vm.new_value_error("cuboid 须给 hx / hy（半尺寸，米）"));
                };
                SfColliderBuilder::cuboid(hx.into_float() as f32, hy.into_float() as f32)
            }
            "ball" => {
                let Some(r) = args.radius else {
                    return Err(vm.new_value_error("ball 须给 radius（米）"));
                };
                SfColliderBuilder::ball(r.into_float() as f32)
            }
            "capsule" => {
                let (Some(hh), Some(r)) = (args.half_height, args.radius) else {
                    return Err(vm.new_value_error("capsule 须给 half_height / radius（米）"));
                };
                SfColliderBuilder::capsule_y(hh.into_float() as f32, r.into_float() as f32)
            }
            "segment" => {
                let (Some(ax), Some(ay), Some(bx), Some(by)) =
                    (args.ax, args.ay, args.bx, args.by)
                else {
                    return Err(vm.new_value_error("segment 须给 ax ay bx by（线段两端点）"));
                };
                SfColliderBuilder::segment(
                    [ax.into_float() as f32, ay.into_float() as f32].into(),
                    [bx.into_float() as f32, by.into_float() as f32].into(),
                )
            }
            "triangle" => {
                let (Some(x1), Some(y1), Some(x2), Some(y2), Some(x3), Some(y3)) = (
                    args.x1, args.y1, args.x2, args.y2, args.x3, args.y3,
                ) else {
                    return Err(vm.new_value_error("triangle 须给 x1 y1 x2 y2 x3 y3（三顶点）"));
                };
                SfColliderBuilder::triangle(
                    [x1.into_float() as f32, y1.into_float() as f32].into(),
                    [x2.into_float() as f32, y2.into_float() as f32].into(),
                    [x3.into_float() as f32, y3.into_float() as f32].into(),
                )
            }
            "voxels" => {
                let (Some(vs), Some(vox)) = (args.voxel_size, args.voxels.clone()) else {
                    return Err(
                        vm.new_value_error("voxels 须给 voxel_size（方格边长，米）/ voxels（扁平格子坐标）")
                    );
                };
                if vox.is_empty() || vox.len() % 2 != 0 {
                    return Err(vm.new_value_error("voxels 长度须为 2 的倍数（扁平 i,j）"));
                }
                let s = vs.into_float() as f32;
                let cells: Vec<_> = vox
                    .chunks_exact(2)
                    .map(|c| SfIVector2::new(c[0], c[1]))
                    .collect();
                SfColliderBuilder::voxels([s, s].into(), &cells)
            }
            "polyline" => {
                let Some(verts) = args.vertices.as_ref() else {
                    return Err(vm.new_value_error("polyline 须给 vertices（扁平 [x,y, ...]）"));
                };
                let vs = flat_vertices_2d(verts, vm)?;
                let idx = match args.indices.as_ref() {
                    Some(ix) => {
                        if ix.len() % 2 != 0 {
                            return Err(vm.new_value_error("polyline 的 indices 长度须为 2 的倍数"));
                        }
                        Some(ix.chunks_exact(2).map(|c| [c[0], c[1]]).collect())
                    }
                    None => None,
                };
                SfColliderBuilder::polyline(vs, idx)
            }
            "trimesh" => {
                let (Some(verts), Some(ix)) = (args.vertices.as_ref(), args.indices.as_ref())
                else {
                    return Err(vm.new_value_error("trimesh 须给 vertices / indices"));
                };
                if ix.len() % 3 != 0 {
                    return Err(vm.new_value_error("trimesh 的 indices 长度须为 3 的倍数"));
                }
                let vs = flat_vertices_2d(verts, vm)?;
                let tris: Vec<[u32; 3]> = ix.chunks_exact(3).map(|c| [c[0], c[1], c[2]]).collect();
                SfColliderBuilder::trimesh(vs, tris)
                    .map_err(|e| vm.new_value_error(format!("trimesh 构造失败：{e:?}")))?
            }
            "convex_polygon" => {
                let Some(verts) = args.vertices.as_ref() else {
                    return Err(vm.new_value_error("convex_polygon 须给 vertices（逆时针凸多边形）"));
                };
                let vs = flat_vertices_2d(verts, vm)?;
                SfColliderBuilder::convex_polyline(vs).ok_or_else(|| {
                    vm.new_value_error("convex_polygon 顶点非法（须凸、≥ 3 点、逆时针）")
                })?
            }
            "convex_hull" => {
                let Some(verts) = args.vertices.as_ref() else {
                    return Err(vm.new_value_error("convex_hull 须给 vertices（任意点集）"));
                };
                let vs = flat_vertices_2d(verts, vm)?;
                SfColliderBuilder::convex_hull(&vs)
                    .ok_or_else(|| vm.new_value_error("convex_hull 退化（点数不足或共线）"))?
            }
            "round_cuboid" => {
                let (Some(hx), Some(hy)) = (args.hx, args.hy) else {
                    return Err(vm.new_value_error("round_cuboid 须给 hx / hy"));
                };
                let br = args.border_radius.map(|v| v.into_float() as f32).unwrap_or(0.0);
                SfColliderBuilder::round_cuboid(
                    hx.into_float() as f32,
                    hy.into_float() as f32,
                    br,
                )
            }
            "heightfield" => {
                let (Some(hs), Some(sc)) = (args.heights.as_ref(), args.scale) else {
                    return Err(vm.new_value_error("heightfield 须给 heights / scale（单元格尺寸）"));
                };
                if hs.len() < 2 {
                    return Err(vm.new_value_error("heightfield 高度列数须 ≥ 2"));
                }
                SfColliderBuilder::heightfield(
                    flat_floats(hs, vm)?,
                    [sc.0, sc.1].into(),
                )
            }
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'cuboid' / 'ball' / 'capsule' / 'segment' / 'triangle' / 'voxels' / \
                     'polyline' / 'trimesh' / 'convex_polygon' / 'convex_hull' / 'round_cuboid' / \
                     'heightfield'，实际 {other:?}"
                )))
            }
        };
        if let Some(t) = args.translation {
            c = c.translation([t.0, t.1].into());
        }
        if let Some(f) = args.friction {
            c = c.friction(f.into_float() as f32);
        }
        if let Some(r) = args.restitution {
            c = c.restitution(r.into_float() as f32);
        }
        if let Some(d) = args.density {
            c = c.density(d.into_float() as f32);
        }
        if args.sensor.unwrap_or(false) {
            c = c.sensor(true);
        }
        // 碰撞分组（两 kwarg 同给生效——位掩码语义见字段注释）
        if let (Some(m), Some(f)) = (args.groups_memberships, args.groups_filter) {
            c = c.collision_groups(InteractionGroups::new(
                SfGroup::from_bits_truncate(m),
                SfGroup::from_bits_truncate(f),
                InteractionTestMode::And,
            ));
        }
        // 事件位集合并（碰撞事件 + 冲击力事件可同开）
        let mut ev = SfActiveEvents::default();
        if args.events.unwrap_or(false) {
            ev |= SfActiveEvents::COLLISION_EVENTS;
        }
        if args.force_events.unwrap_or(false) {
            ev |= SfActiveEvents::CONTACT_FORCE_EVENTS;
            if let Some(t) = args.force_threshold {
                c = c.contact_force_event_threshold(t.into_float() as f32);
            }
        }
        if ev != SfActiveEvents::default() {
            c = c.active_events(ev);
        }
        Ok(Self {
            builder: RefCell::new(Some(c)),
        })
    }
}

/// SoftBodyBuilder(kind="disk"|"grid"|"rope"|"polygon", 形状参数…, 材质参数…)
///
/// 形状参数按 kind：`disk`（center + radius + particles）/ `grid`
/// （center + half_extents + nx ny）/ `rope`（start + end + particles）/
/// `polygon`（points 逆时针点列）。材质参数对所有 kind 通用。
#[derive(FromArgs)]
pub(crate) struct SoftBodyBuilderArgs {
    /// 软体形状（rapier 原生便捷构造器的对应物）
    #[pyarg(any)]
    pub(crate) kind: String,
    /// disk/grid 中心（米；缺省原点）
    #[pyarg(any, optional)]
    pub(crate) center: Option<SfFPoint>,
    /// disk 半径（米）
    #[pyarg(any, optional)]
    pub(crate) radius: Option<ArgIntoFloat>,
    /// disk 边界粒子数 / rope 粒子数（缺省 24 / 10）
    #[pyarg(any, optional)]
    pub(crate) particles: Option<u32>,
    /// grid 半尺寸 (hx, hy)（米）
    #[pyarg(any, optional)]
    pub(crate) half_extents: Option<SfFPoint>,
    /// grid 顶点列数 / 行数（缺省 4 / 4）
    #[pyarg(any, optional)]
    pub(crate) nx: Option<u32>,
    #[pyarg(any, optional)]
    pub(crate) ny: Option<u32>,
    /// rope 起点 / 终点（米）
    #[pyarg(any, optional)]
    pub(crate) start: Option<SfFPoint>,
    #[pyarg(any, optional)]
    pub(crate) end: Option<SfFPoint>,
    /// polygon 顶点列（逆时针；[(x, y), ...]）
    #[pyarg(any, optional)]
    pub(crate) points: Option<Vec<SfFPoint>>,
    /// 全族约束自然频率（Hz；缺省 20——越大越硬）
    #[pyarg(any, optional)]
    pub(crate) edge_frequency: Option<ArgIntoFloat>,
    /// 全族阻尼比（缺省 1.0）
    #[pyarg(any, optional)]
    pub(crate) edge_damping: Option<ArgIntoFloat>,
    /// 面积/体积保持（闭合面内一块材料一条约束）
    #[pyarg(any, optional)]
    pub(crate) volume_preservation: Option<bool>,
    /// 目标面积倍率（> 1 充气膨胀——"压力 blob"）
    #[pyarg(any, optional)]
    pub(crate) volume_factor: Option<ArgIntoFloat>,
    /// 形状匹配（把粒子拉向最佳刚体位姿——果冻感）
    #[pyarg(any, optional)]
    pub(crate) shape_matching: Option<bool>,
    /// 自碰撞（自身表面折进去时互相顶住）
    #[pyarg(any, optional)]
    pub(crate) self_contacts: Option<bool>,
    /// 每粒子质量（千克；缺省 1）
    #[pyarg(any, optional)]
    pub(crate) mass: Option<ArgIntoFloat>,
    /// 粒子半径（米；缺省按网格步长——软体的碰撞厚度）
    #[pyarg(any, optional)]
    pub(crate) particle_radius: Option<ArgIntoFloat>,
    /// 线性阻尼（速度衰减）
    #[pyarg(any, optional)]
    pub(crate) linear_damping: Option<ArgIntoFloat>,
    /// 重力缩放（0 = 悬浮，1 = 正常）
    #[pyarg(any, optional)]
    pub(crate) gravity_scale: Option<ArgIntoFloat>,
    /// 撕裂应变（超出即断，缺省不断）
    #[pyarg(any, optional)]
    pub(crate) tear_strain: Option<ArgIntoFloat>,
}

impl Constructor for PySoftBodyBuilder {
    type Args = SoftBodyBuilderArgs;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        vm: &VirtualMachine,
    ) -> PyResult<Self> {
        let center = args.center.map(|c| [c.0, c.1].into()).unwrap_or_default();
        let mut b = match args.kind.as_str() {
            "disk" => {
                let Some(r) = args.radius else {
                    return Err(vm.new_value_error("disk 须给 radius（半径，米）"));
                };
                SfSoftBodyBuilder::disk(
                    center,
                    r.into_float() as f32,
                    args.particles.unwrap_or(24) as usize,
                )
            }
            "grid" => {
                let Some(he) = args.half_extents else {
                    return Err(vm.new_value_error("grid 须给 half_extents（半尺寸，米）"));
                };
                SfSoftBodyBuilder::grid(
                    center,
                    [he.0, he.1].into(),
                    args.nx.unwrap_or(4) as usize,
                    args.ny.unwrap_or(4) as usize,
                )
            }
            "rope" => {
                let (Some(s), Some(e)) = (args.start, args.end) else {
                    return Err(vm.new_value_error("rope 须给 start / end（端点，米）"));
                };
                SfSoftBodyBuilder::rope(
                    [s.0, s.1].into(),
                    [e.0, e.1].into(),
                    args.particles.unwrap_or(10) as usize,
                )
            }
            "polygon" => {
                let Some(pts) = args.points else {
                    return Err(vm.new_value_error("polygon 须给 points（[(x, y), ...] 逆时针）"));
                };
                let pts: Vec<_> = pts.iter().map(|p| [p.0, p.1].into()).collect();
                SfSoftBodyBuilder::polygon(pts)
            }
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'disk' / 'grid' / 'rope' / 'polygon'，实际 {other:?}"
                )))
            }
        };
        if args.edge_frequency.is_some() || args.edge_damping.is_some() {
            b = b.softness(SfSpringCoefficients::new(
                args.edge_frequency
                    .map(|v| v.into_float() as f32)
                    .unwrap_or(20.0),
                args.edge_damping.map(|v| v.into_float() as f32).unwrap_or(1.0),
            ));
        }
        if let Some(v) = args.volume_preservation {
            b = b.volume_preservation(v);
        }
        if let Some(f) = args.volume_factor {
            b = b.volume_factor(f.into_float() as f32);
        }
        if let Some(v) = args.shape_matching {
            b = b.shape_matching(v);
        }
        if let Some(v) = args.self_contacts {
            b = b.self_contacts(v);
        }
        if let Some(m) = args.mass {
            b = b.particle_mass(m.into_float() as f32);
        }
        if let Some(r) = args.particle_radius {
            b = b.particle_radius(r.into_float() as f32);
        }
        if let Some(d) = args.linear_damping {
            b = b.linear_damping(d.into_float() as f32);
        }
        if let Some(g) = args.gravity_scale {
            b = b.gravity_scale(g.into_float() as f32);
        }
        if let Some(t) = args.tear_strain {
            b = b.tear_strain(t.into_float() as f32);
        }
        Ok(Self {
            builder: RefCell::new(Some(b)),
        })
    }
}

/// DebugDraw(collider_shapes=True, contacts=True, joints=False,
///           aabbs=False, axes=False, soft_bodies=False, soft_stress=False)
/// ——渲染内容位集（rapier 原生语义）
#[derive(FromArgs)]
pub(crate) struct DebugDrawArgs {
    #[pyarg(any, optional)]
    pub(crate) collider_shapes: Option<bool>,
    #[pyarg(any, optional)]
    pub(crate) contacts: Option<bool>,
    #[pyarg(any, optional)]
    pub(crate) joints: Option<bool>,
    #[pyarg(any, optional)]
    pub(crate) aabbs: Option<bool>,
    #[pyarg(any, optional)]
    pub(crate) axes: Option<bool>,
    /// 软体元素线框（结构边 + 网格边；rapier DebugRenderMode::SOFT_BODIES）
    #[pyarg(any, optional)]
    pub(crate) soft_bodies: Option<bool>,
    /// 软体按载荷着色（松弛→受载渐变，配 soft_bodies 用）
    #[pyarg(any, optional)]
    pub(crate) soft_stress: Option<bool>,
    /// 求解器实际使用的接触约束（测穿模/接触点数用）
    #[pyarg(any, optional)]
    pub(crate) solver_contacts: Option<bool>,
    /// 伪法线（调试法线朝向/接触面方向）
    #[pyarg(any, optional)]
    pub(crate) pseudo_normals: Option<bool>,
    /// 软体体积接触
    #[pyarg(any, optional)]
    pub(crate) soft_volume_contacts: Option<bool>,
}

fn mode_from_args(
    args: &DebugDrawArgs,
    base: DebugRenderMode,
) -> DebugRenderMode {
    let mut m = base;
    let set = |on: Option<bool>, flag: DebugRenderMode, m: &mut DebugRenderMode| match on {
        Some(true) => *m |= flag,
        Some(false) => *m &= !flag,
        None => {}
    };
    set(args.collider_shapes, DebugRenderMode::COLLIDER_SHAPES, &mut m);
    set(args.contacts, DebugRenderMode::CONTACTS, &mut m);
    set(args.joints, DebugRenderMode::JOINTS, &mut m);
    set(args.aabbs, DebugRenderMode::COLLIDER_AABBS, &mut m);
    set(args.axes, DebugRenderMode::RIGID_BODY_AXES, &mut m);
    set(args.soft_bodies, DebugRenderMode::SOFT_BODIES, &mut m);
    set(args.soft_stress, DebugRenderMode::SOFT_BODY_STRESS, &mut m);
    set(args.solver_contacts, DebugRenderMode::SOLVER_CONTACTS, &mut m);
    set(args.pseudo_normals, DebugRenderMode::PSEUDO_NORMALS, &mut m);
    set(args.soft_volume_contacts, DebugRenderMode::SOFT_VOLUME_CONTACTS, &mut m);
    m
}

impl Constructor for PyDebugDraw {
    type Args = DebugDrawArgs;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        _vm: &VirtualMachine,
    ) -> PyResult<Self> {
        // 缺省 = 原生 DebugDraw::default() 的位集（COLLIDER_SHAPES | CONTACTS）
        let base = DebugRenderMode::COLLIDER_SHAPES | DebugRenderMode::CONTACTS;
        let mode = mode_from_args(&args, base);
        Ok(Self {
            inner: RefCell::new(SfDebugDraw::new(mode)),
        })
    }
}

/// DebugLinesRenderer()——调试线绘制器（GPU 惰性装配：首次 draw() 时
/// 须已 set_mode；v3.1：ppm 参数退役——相机 = 显式 set_mvp 或跟随
/// Screen.camera，无像素/米正交兜底态）
#[derive(FromArgs)]
pub(crate) struct DebugLinesRendererArgs {}

impl Constructor for PyDebugLinesRenderer {
    type Args = DebugLinesRendererArgs;

    fn py_new(
        _cls: &Py<PyType>,
        _args: Self::Args,
        _vm: &VirtualMachine,
    ) -> PyResult<Self> {
        Ok(Self {
            follow_global: Cell::new(true),
            explicit_mvp: RefCell::new(None),
            states: RefCell::new(Vec::new()),
        })
    }
}

// ── 渲染器惰性装配状态（GPU 句柄在首次 draw 时取——set_mode 后必有）──

pub(crate) struct RendererGpu {
    pub(crate) renderer: SfDebugLinesRenderer,
    pub(crate) access: Arc<starfish_render::render_resource_access::RenderResourceAccess>,
    pub(crate) viewport: (u32, u32),
}

// ── pymethod 实现（#[pyclass] impl 块——每类型 crate 内唯一）──────

// builder 无实例方法面——仅声明构造协议归属（RP 空属性 impl 块）
#[pyclass(with(Constructor))]
impl PyRigidBodyBuilder {}

#[pyclass(with(Constructor))]
impl PyColliderBuilder {}

#[pyclass(with(Constructor))]
impl PySoftBodyBuilder {}

#[pyclass(with(Constructor))]
impl PyPhysicsWorld {
    /// step_frame(real_dt) -> int：真实帧距累积积分（0 = 余量不足一步；
    /// 上限节流防死亡螺旋）
    #[pymethod]
    fn step_frame(&self, real_dt: ArgIntoFloat) -> u32 {
        self.inner
            .borrow_mut()
            .step_frame_with_events(real_dt.into_float() as f32, &*self.collector.borrow())
    }

    /// step()：固定步长积分一次
    #[pymethod]
    fn step(&self) {
        self.inner.borrow_mut().step();
    }

    /// set_dt(dt)：固定步长（秒）
    #[pymethod]
    fn set_dt(&self, dt: ArgIntoFloat) {
        self.inner.borrow_mut().set_dt(dt.into_float() as f32);
    }

    /// sim_time() -> float：已仿真时长（秒；与真实时间解耦）
    #[pymethod]
    fn sim_time(&self) -> f32 {
        self.inner.borrow().sim_time()
    }

    /// insert(body_builder, collider_builder) -> (body_handle, collider_handle)
    /// ——handle 是不透明 int（黑盒，回传给查询方法）；builder 一次性消费
    #[pymethod]
    fn insert(
        &self,
        body: PyRef<PyRigidBodyBuilder>,
        collider: PyRef<PyColliderBuilder>,
        vm: &VirtualMachine,
    ) -> PyResult<(u64, u64)> {
        let rb = body
            .builder
            .borrow_mut()
            .take()
            .ok_or_else(|| vm.new_value_error("RigidBodyBuilder 已被消费（insert 一次性，重建再插）"))?;
        let cb = collider
            .builder
            .borrow_mut()
            .take()
            .ok_or_else(|| vm.new_value_error("ColliderBuilder 已被消费（insert 一次性，重建再插）"))?;
        let (bh, ch) = self.inner.borrow_mut().get().insert(rb, cb);
        Ok((pack_body(bh), pack_collider(ch)))
    }

    /// add_collider(body_handle, collider_builder) -> collider_handle：给已有
    /// 刚体再挂一个碰撞体（单刚体多碰撞体 = 复合形状的正解——insert 只收
    /// 一个碰撞体）
    #[pymethod]
    fn add_collider(
        &self,
        body_handle: u64,
        collider: PyRef<PyColliderBuilder>,
        vm: &VirtualMachine,
    ) -> PyResult<u64> {
        let cb = collider.builder.borrow_mut().take().ok_or_else(|| {
            vm.new_value_error("ColliderBuilder 已被消费（add_collider 一次性，重建再挂）")
        })?;
        let mut w = self.inner.borrow_mut();
        let ch = w
            .get()
            .insert_collider(cb, Some(unpack_body(body_handle)));
        Ok(pack_collider(ch))
    }

    /// remove_collider(collider_handle) -> bool：单独摘除一个碰撞体
    /// （刚体保留；无效句柄 False）
    #[pymethod]
    fn remove_collider(&self, collider_handle: u64) -> bool {
        self.inner
            .borrow_mut()
            .get()
            .remove_collider(unpack_collider(collider_handle))
            .is_some()
    }

    // ── 软体面（rapier 原生 deformable body：FEM / 形状匹配 + 软接触）──

    /// insert_soft_body(soft_body_builder) -> soft_body_handle
    /// ——软体自带隐藏根刚体与碰撞面；builder 一次性消费
    #[pymethod]
    fn insert_soft_body(
        &self,
        body: PyRef<PySoftBodyBuilder>,
        vm: &VirtualMachine,
    ) -> PyResult<u64> {
        let sb = body.builder.borrow_mut().take().ok_or_else(|| {
            vm.new_value_error("SoftBodyBuilder 已被消费（insert_soft_body 一次性，重建再插）")
        })?;
        let h = self.inner.borrow_mut().get().insert_soft_body(sb);
        Ok(pack_soft_body(h))
    }

    /// remove_soft_body(soft_body_handle) -> bool（连同根刚体与碰撞面一并移除）
    #[pymethod]
    fn remove_soft_body(&self, soft_body_handle: u64, vm: &VirtualMachine) -> PyResult<bool> {
        self.inner
            .borrow_mut()
            .get()
            .remove_soft_body(unpack_soft_body(soft_body_handle))
            .map(|_| true)
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))
    }

    /// soft_body_particles(soft_body_handle) -> Array：粒子当前世界位置
    ///（f32 平铺 xy）。每帧都要的调试/实例化数据，句柄出口不产生 PyFloat。
    #[pymethod]
    fn soft_body_particles(
        &self,
        soft_body_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let sb = w
            .get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        let mut f: Vec<f32> = Vec::new();
        for p in sb.particle_positions() {
            f.extend_from_slice(&[p.x, p.y]);
        }
        Ok(PyArray::from_f32(vm, &f))
    }

    /// soft_body_cells(soft_body_handle) -> Array[u32]：三角网格边表
    ///（平铺 i,j,k；逐格按粒子位置取点填充绘制）
    #[pymethod]
    fn soft_body_cells(
        &self,
        soft_body_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let sb = w
            .get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        let mut idx: Vec<u32> = Vec::with_capacity(sb.cells().len() * 3);
        for c in sb.cells() {
            for v in c.vertices.iter() {
                idx.push(*v as u32);
            }
        }
        Ok(PyArray::from_u32(vm, &idx))
    }

    /// soft_body_edges(soft_body_handle) -> Array[u32]：约束边表（平铺 i,j）
    #[pymethod]
    fn soft_body_edges(
        &self,
        soft_body_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let sb = w
            .get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        let mut idx: Vec<u32> = Vec::with_capacity(sb.edges().len() * 2);
        for e in sb.edges() {
            for v in e.vertices.iter() {
                idx.push(*v as u32);
            }
        }
        Ok(PyArray::from_u32(vm, &idx))
    }

    /// set_particle_position(soft_body_handle, index, (x, y))：瞬移粒子
    /// （拖拽/重置用；越界 index 报 value_error）
    #[pymethod]
    fn set_particle_position(
        &self,
        soft_body_handle: u64,
        index: u32,
        pos: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let sb = w
            .get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        if index as usize >= sb.num_particles() {
            return Err(vm.new_value_error(format!(
                "粒子下标越界：{} / {} 个粒子",
                index,
                sb.num_particles()
            )));
        }
        sb.set_particle_position(index as usize, [pos.0, pos.1].into());
        Ok(())
    }

    /// soft_body_velocities(soft_body_handle) -> Array：粒子速度（f32 平铺
    /// xy；做风/爆风吹布、读抖动强度都用它）
    #[pymethod]
    fn soft_body_velocities(
        &self,
        soft_body_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let sb = w
            .get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        let mut f: Vec<f32> = Vec::new();
        for v in sb.particle_velocities() {
            f.extend_from_slice(&[v.x, v.y]);
        }
        Ok(PyArray::from_f32(vm, &f))
    }

    /// set_particle_velocity(soft_body_handle, index, (vx, vy))：给粒子抛速度
    /// （冲击/拖动/重置初速）
    #[pymethod]
    fn set_particle_velocity(
        &self,
        soft_body_handle: u64,
        index: u32,
        vel: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let sb = w
            .get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        if index as usize >= sb.num_particles() {
            return Err(vm.new_value_error(format!(
                "粒子下标越界：{} / {} 个粒子",
                index,
                sb.num_particles()
            )));
        }
        sb.set_particle_velocity(index as usize, [vel.0, vel.1].into());
        Ok(())
    }

    /// soft_body_particle_count(soft_body_handle) -> int：粒子数
    #[pymethod]
    fn soft_body_particle_count(&self, soft_body_handle: u64, vm: &VirtualMachine) -> PyResult<usize> {
        let w = self.inner.borrow();
        Ok(w.get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .num_particles())
    }

    /// soft_body_volume(soft_body_handle) -> float：当前体积/面积（压强
    /// 反馈、充气程度监控）
    #[pymethod]
    fn soft_body_volume(&self, soft_body_handle: u64, vm: &VirtualMachine) -> PyResult<f32> {
        let w = self.inner.borrow();
        Ok(w.get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .volume())
    }

    /// set_soft_body_volume_factor(soft_body_handle, factor)：运行时改压力
    /// 目标（充气/放气——压力软体的呼吸）
    #[pymethod]
    fn set_soft_body_volume_factor(
        &self,
        soft_body_handle: u64,
        factor: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .set_volume_factor(factor.into_float() as f32);
        Ok(())
    }

    /// set_particle_pinned(soft_body_handle, index, pinned)：**运行时钉住/
    /// 松开**某个粒子（抓布料一角、松手掉落；钉住 = 无限质量、按速度
    /// 或目标点运动）
    #[pymethod]
    fn set_particle_pinned(
        &self,
        soft_body_handle: u64,
        index: u32,
        pinned: bool,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let sb = w
            .get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        if index as usize >= sb.num_particles() {
            return Err(vm.new_value_error(format!(
                "粒子下标越界：{index} / {} 个粒子",
                sb.num_particles()
            )));
        }
        sb.set_particle_pinned(index as usize, pinned);
        Ok(())
    }

    /// particle_is_pinned(soft_body_handle, index) -> bool
    #[pymethod]
    fn particle_is_pinned(
        &self,
        soft_body_handle: u64,
        index: u32,
        vm: &VirtualMachine,
    ) -> PyResult<bool> {
        let w = self.inner.borrow();
        let sb = w
            .get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        if index as usize >= sb.num_particles() {
            return Err(vm.new_value_error(format!(
                "粒子下标越界：{index} / {} 个粒子",
                sb.num_particles()
            )));
        }
        Ok(sb
            .particles()
            .get(index as usize)
            .map(|p| p.is_pinned())
            .unwrap_or(false))
    }

    /// set_particle_kinematic_target(soft_body_handle, index, (x, y))：
    /// 给**钉住的**粒子一个目标点（下一步平稳移过去——悬挂物被搬运）
    #[pymethod]
    fn set_particle_kinematic_target(
        &self,
        soft_body_handle: u64,
        index: u32,
        target: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let sb = w
            .get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        if index as usize >= sb.num_particles() {
            return Err(vm.new_value_error(format!(
                "粒子下标越界：{index} / {} 个粒子",
                sb.num_particles()
            )));
        }
        sb.set_particle_kinematic_target(index as usize, [target.0, target.1].into());
        Ok(())
    }

    // ── 软体力 / 冲量（风、爆炸——按粒子或整体施加）──────────────

    /// soft_body_apply_force(soft_body_handle, (fx, fy))：整体施加持续力
    /// （风场；下一帧 reset 后清空，逐帧给）
    #[pymethod]
    fn soft_body_apply_force(
        &self,
        soft_body_handle: u64,
        force: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .add_force([force.0, force.1].into(), true);
        Ok(())
    }

    /// soft_body_apply_particle_force(soft_body_handle, index, (fx, fy))：
    /// 只在某个粒子上施力（捏一角）
    #[pymethod]
    fn soft_body_apply_particle_force(
        &self,
        soft_body_handle: u64,
        index: u32,
        force: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let sb = w
            .get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        if index as usize >= sb.num_particles() {
            return Err(vm.new_value_error(format!(
                "粒子下标越界：{index} / {} 个粒子",
                index as usize
            )));
        }
        sb.add_particle_force(index as usize, [force.0, force.1].into(), true);
        Ok(())
    }

    /// soft_body_apply_impulse(soft_body_handle, (ix, iy))：整体瞬时冲量（爆炸）
    #[pymethod]
    fn soft_body_apply_impulse(
        &self,
        soft_body_handle: u64,
        impulse: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .apply_impulse([impulse.0, impulse.1].into(), true);
        Ok(())
    }

    /// soft_body_apply_particle_impulse(soft_body_handle, index, (ix, iy))
    #[pymethod]
    fn soft_body_apply_particle_impulse(
        &self,
        soft_body_handle: u64,
        index: u32,
        impulse: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let sb = w
            .get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        if index as usize >= sb.num_particles() {
            return Err(vm.new_value_error(format!(
                "粒子下标越界：{index} / {} 个粒子",
                index as usize
            )));
        }
        sb.apply_particle_impulse(index as usize, [impulse.0, impulse.1].into(), true);
        Ok(())
    }

    /// soft_body_reset_forces(soft_body_handle)：清空累积外力
    #[pymethod]
    fn soft_body_reset_forces(&self, soft_body_handle: u64, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .reset_forces(true);
        Ok(())
    }

    /// soft_body_mass(soft_body_handle) -> float / soft_body_center_of_mass(...)
    /// -> (x, y)：软体质量与世界系质心
    #[pymethod]
    fn soft_body_mass(&self, soft_body_handle: u64, vm: &VirtualMachine) -> PyResult<f32> {
        let w = self.inner.borrow();
        Ok(w.get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .mass())
    }

    /// soft_body_center_of_mass(soft_body_handle) -> (x, y)
    #[pymethod]
    fn soft_body_center_of_mass(
        &self,
        soft_body_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<(f32, f32)> {
        let w = self.inner.borrow();
        let c = w
            .get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .center_of_mass();
        Ok((c.x, c.y))
    }

    /// translation(body_handle) -> (x, y)（米，世界系）
    #[pymethod]
    fn translation(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<(f32, f32)> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        let t = body.translation();
        Ok((t.x, t.y))
    }

    /// rotation(body_handle) -> float（弧度）
    #[pymethod]
    fn rotation(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<f32> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        Ok(body.rotation().angle())
    }

    /// linvel(body_handle) -> (vx, vy)（米/秒）
    #[pymethod]
    fn linvel(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<(f32, f32)> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        let v = body.linvel();
        Ok((v.x, v.y))
    }

    /// is_sleeping(body_handle) -> bool（静止体休眠态）
    #[pymethod]
    fn is_sleeping(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<bool> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        Ok(body.is_sleeping())
    }

    // ── 写入面（2D v2：游戏操控 / 触发器 / 查询）──────────────────

    /// set_translation(body_handle, (x, y))：瞬移（自动唤醒）
    #[pymethod]
    fn set_translation(&self, body_handle: u64, pos: SfFPoint, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_translation([pos.0, pos.1].into(), true);
        Ok(())
    }

    /// set_rotation(body_handle, angle)：设姿态（弧度；自动唤醒）
    #[pymethod]
    fn set_rotation(&self, body_handle: u64, angle: ArgIntoFloat, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_rotation(
            rapier_starfish_debug::dim2::prelude::Rotation::new(angle.into_float() as f32),
            true,
        );
        Ok(())
    }

    /// set_linvel(body_handle, (vx, vy))：设线速度（自动唤醒）
    #[pymethod]
    fn set_linvel(&self, body_handle: u64, v: SfFPoint, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_linvel([v.0, v.1].into(), true);
        Ok(())
    }

    /// set_angvel(body_handle, w)：设角速度（自动唤醒）
    #[pymethod]
    fn set_angvel(&self, body_handle: u64, w: ArgIntoFloat, vm: &VirtualMachine) -> PyResult<()> {
        let mut world = self.inner.borrow_mut();
        let body = world
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_angvel(w.into_float() as f32, true);
        Ok(())
    }

    /// apply_impulse(body_handle, (ix, iy))：施加冲量（自动唤醒）
    #[pymethod]
    fn apply_impulse(&self, body_handle: u64, impulse: SfFPoint, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.apply_impulse([impulse.0, impulse.1].into(), true);
        Ok(())
    }

    /// wake_up(body_handle)：唤醒休眠体
    #[pymethod]
    fn wake_up(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get().wake_up(unpack_body(body_handle), false);
        Ok(())
    }

    /// apply_force(body_handle, (fx, fy))：持续力（**每帧都要重新施加**——
    /// 力在每步积分后清零，等价 rapier `add_force`）
    #[pymethod]
    fn apply_force(&self, body_handle: u64, force: SfFPoint, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.add_force([force.0, force.1].into(), true);
        Ok(())
    }

    /// add_force_at_point(body_handle, (fx, fy), (px, py))：在世界点施力
    /// （自带由力臂产生的力矩——击打/推力偏心的自然来源）
    #[pymethod]
    fn add_force_at_point(
        &self,
        body_handle: u64,
        force: SfFPoint,
        point: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.add_force_at_point([force.0, force.1].into(), [point.0, point.1].into(), true);
        Ok(())
    }

    /// apply_torque(body_handle, torque)：持续力矩（每帧重施加）
    #[pymethod]
    fn apply_torque(&self, body_handle: u64, torque: ArgIntoFloat, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.add_torque(torque.into_float() as f32, true);
        Ok(())
    }

    /// apply_torque_impulse(body_handle, torque)：角冲量（一次解除角动量）
    #[pymethod]
    fn apply_torque_impulse(
        &self,
        body_handle: u64,
        torque: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.apply_torque_impulse(torque.into_float() as f32, true);
        Ok(())
    }

    /// apply_impulse_at_point(body_handle, (ix, iy), (px, py))：在世界点
    /// 施加冲量（球棒击球：冲量 + 由力臂产生的角冲量）
    #[pymethod]
    fn apply_impulse_at_point(
        &self,
        body_handle: u64,
        impulse: SfFPoint,
        point: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.apply_impulse_at_point([impulse.0, impulse.1].into(), [point.0, point.1].into(), true);
        Ok(())
    }

    /// reset_forces(body_handle)：清零累积的力与力矩
    #[pymethod]
    fn reset_forces(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.reset_forces(true);
        body.reset_torques(true);
        Ok(())
    }

    /// angvel(body_handle) -> float：角速度（弧度/秒）
    #[pymethod]
    fn angvel(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<f32> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        Ok(body.angvel())
    }

    /// mass(body_handle) -> float：刚体总质量（千克；由碰撞体密度累加，
    /// fixed 体为 0）
    #[pymethod]
    fn mass(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<f32> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        Ok(body.mass())
    }

    /// gravity_scale(body_handle) -> float：重力缩放系数
    #[pymethod]
    fn gravity_scale(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<f32> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        Ok(body.gravity_scale())
    }

    /// set_gravity_scale(body_handle, scale)：逐体改重力（0 = 悬浮，
    /// 负数 = 反重力——气球/羽毛/失重区）
    #[pymethod]
    fn set_gravity_scale(
        &self,
        body_handle: u64,
        scale: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_gravity_scale(scale.into_float() as f32, true);
        Ok(())
    }

    /// set_body_type(body_handle, kind)：运行时切类型（"dynamic" /
    /// "fixed" / "kinematic"——拾取物变平台、碎块变静止、复活体归位）
    #[pymethod]
    fn set_body_type(&self, body_handle: u64, kind: String, vm: &VirtualMachine) -> PyResult<()> {
        let ty = match kind.as_str() {
            "dynamic" => rapier_starfish_debug::dim2::prelude::RigidBodyType::Dynamic,
            "fixed" => rapier_starfish_debug::dim2::prelude::RigidBodyType::Fixed,
            "kinematic" => rapier_starfish_debug::dim2::prelude::RigidBodyType::KinematicPositionBased,
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'dynamic' / 'fixed' / 'kinematic'，实际 {other:?}"
                )))
            }
        };
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_body_type(ty, true);
        Ok(())
    }

    /// set_locked_axes(body_handle, lock_translations=False,
    ///                 lock_rotations=False)：运行时锁自由度（门只允许转、
    /// 电梯只允许升）
    #[pymethod]
    fn set_locked_axes(
        &self,
        body_handle: u64,
        lock_translations: OptionalOption<bool>,
        lock_rotations: OptionalOption<bool>,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        if let Some(lt) = lock_translations.flatten() {
            body.lock_translations(lt, true);
        }
        if let Some(lr) = lock_rotations.flatten() {
            body.lock_rotations(lr, true);
        }
        Ok(())
    }

    /// set_next_kinematic_translation(body_handle, (x, y))：位置式运动学的
    /// **目标位姿**（下一帧按 dt 插值过去并产生真实速度——推箱/载人的
    /// 正解；直接 set_translation 是瞬移，推不动东西）
    #[pymethod]
    fn set_next_kinematic_translation(
        &self,
        body_handle: u64,
        pos: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_next_kinematic_translation([pos.0, pos.1].into());
        Ok(())
    }

    /// set_next_kinematic_rotation(body_handle, angle)：位置式运动学的
    /// 目标朝向（弧度）
    #[pymethod]
    fn set_next_kinematic_rotation(
        &self,
        body_handle: u64,
        angle: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_next_kinematic_rotation(rapier_starfish_debug::dim2::prelude::Rotation::new(
            angle.into_float() as f32,
        ));
        Ok(())
    }

    /// set_ccd_enabled(body_handle, enabled)：运行时开关连续碰撞检测
    #[pymethod]
    fn set_ccd_enabled(
        &self,
        body_handle: u64,
        enabled: bool,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.enable_ccd(enabled);
        Ok(())
    }

    /// is_ccd_enabled(body_handle) -> bool
    #[pymethod]
    fn is_ccd_enabled(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<bool> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        Ok(body.is_ccd_enabled())
    }

    /// set_linear_damping(body_handle, damping)：运行时改线性阻尼
    /// （0 = 无衰减；0.1 像空气阻力缓慢减速；1.0+ 像稠流体很快停）
    #[pymethod]
    fn set_linear_damping(
        &self,
        body_handle: u64,
        damping: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_linear_damping(damping.into_float() as f32);
        Ok(())
    }

    /// linear_damping(body_handle) -> float
    #[pymethod]
    fn linear_damping(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<f64> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        Ok(body.linear_damping() as f64)
    }

    /// set_angular_damping(body_handle, damping)：运行时改角阻尼（自旋衰减）
    #[pymethod]
    fn set_angular_damping(
        &self,
        body_handle: u64,
        damping: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_angular_damping(damping.into_float() as f32);
        Ok(())
    }

    /// angular_damping(body_handle) -> float
    #[pymethod]
    fn angular_damping(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<f64> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        Ok(body.angular_damping() as f64)
    }

    /// set_can_sleep(body_handle, enabled)：运行时开关休眠
    /// （rapier 用阈值实现：关掉 = 两个休眠阈值置 -1，永不入睡）
    #[pymethod]
    fn set_can_sleep(
        &self,
        body_handle: u64,
        enabled: bool,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        let act = body.activation_mut();
        if enabled {
            act.normalized_linear_threshold =
                SfRigidBodyActivation::default_normalized_linear_threshold();
            act.angular_threshold = SfRigidBodyActivation::default_angular_threshold();
        } else {
            act.normalized_linear_threshold = -1.0;
            act.angular_threshold = -1.0;
        }
        Ok(())
    }

    /// can_sleep(body_handle) -> bool
    #[pymethod]
    fn can_sleep(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<bool> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        Ok(body.activation().normalized_linear_threshold >= 0.0)
    }

    /// sleep(body_handle)：立即置休眠（静物凑一批省算力）
    #[pymethod]
    fn sleep(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.sleep();
        Ok(())
    }

    /// set_gravity((gx, gy))：改重力（下一帧生效）
    #[pymethod]
    fn set_gravity(&self, g: SfFPoint) {
        self.inner.borrow_mut().get().gravity = [g.0, g.1].into();
    }

    /// remove_body(body_handle) -> bool：移除刚体（连带其全部碰撞体；
    /// 返回是否存在并已移除）
    #[pymethod]
    fn remove_body(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<bool> {
        let mut w = self.inner.borrow_mut();
        Ok(w.get()
            .remove_body_with_colliders(unpack_body(body_handle), true)
            .is_some())
    }

    /// create_joint(kind="spring"|"fixed"|"revolute"|"prismatic"|"rope",
    ///               body1=, body2=, ...) -> int：脉冲关节创建（返回关节
    /// 句柄——remove_joint 消费）。公共 kwargs：`anchor1` / `anchor2`
    /// 各自体的局部系锚点、`contacts_enabled`、`limits=(lo, hi)` 自由轴
    /// 行程限位、`motor_velocity=` / `motor_max_force=` 速度马达。
    /// - "spring"：`rest_length` / `stiffness` / `damping` 全必填（> 0）
    /// - "fixed"：焊死两体（可带 `softness` 的软焊接不在 v1）
    /// - "revolute"：转动铰（门/轮/摆；限位弧度，马达 弧度/秒）
    /// - "prismatic"：滑动导轨（活塞/电梯；`axis` 缺省 (1,0)，限位米）
    /// - "rope"：绳索（`max_distance` 必填；只拉不推，长度上限）
    /// ⚠️ debug：`DebugDraw(joints=True)` 后 rapier 自绘关节线
    #[pymethod]
    fn create_joint(&self, args: CreateJointArgs, vm: &VirtualMachine) -> PyResult<u64> {
        let mut w = self.inner.borrow_mut();
        let b1 = unpack_body(args.body1);
        let b2 = unpack_body(args.body2);
        let axis = args.axis.unwrap_or(SfFPoint(1.0, 0.0));
        let axis: Vector = [axis.0, axis.1].into();
        // 各 kind 先造 builder，再统一转 GenericJoint 挂限位/马达
        let mut generic: rapier_starfish_debug::dim2::prelude::GenericJoint;
        let main_axis: rapier_starfish_debug::dim2::prelude::JointAxis;
        match args.kind.as_str() {
            "spring" => {
                let (Some(rest), Some(k), Some(d)) =
                    (args.rest_length, args.stiffness, args.damping)
                else {
                    return Err(vm.new_value_error(
                        "spring 须给 rest_length / stiffness / damping",
                    ));
                };
                let (rest, k, d) = (
                    rest.into_float() as f32,
                    k.into_float() as f32,
                    d.into_float() as f32,
                );
                if rest <= 0.0 {
                    return Err(vm.new_value_error("rest_length 须 > 0（上游断言防线）"));
                }
                let mut j = SfSpringJointBuilder2::new(rest, k, d);
                if let Some(a) = args.anchor1 {
                    j = j.local_anchor1([a.0, a.1].into());
                }
                if let Some(a) = args.anchor2 {
                    j = j.local_anchor2([a.0, a.1].into());
                }
                if args.contacts_enabled.unwrap_or(false) {
                    j = j.contacts_enabled(true);
                }
                return Ok(pack_joint(w.get().insert_impulse_joint(b1, b2, j)));
            }
            "fixed" => {
                generic = SfFixedJointBuilder::new().into();
                main_axis = rapier_starfish_debug::dim2::prelude::JointAxis::AngX;
            }
            "revolute" => {
                generic = SfRevoluteJointBuilder::new().into();
                main_axis = rapier_starfish_debug::dim2::prelude::JointAxis::AngX;
            }
            "prismatic" => {
                generic = SfPrismaticJointBuilder::new(axis).into();
                main_axis = rapier_starfish_debug::dim2::prelude::JointAxis::LinX;
            }
            "rope" => {
                let Some(max) = args.max_distance else {
                    return Err(vm.new_value_error("rope 须给 max_distance（最大长度，米）"));
                };
                generic = SfRopeJointBuilder::new(max.into_float() as f32).into();
                main_axis = rapier_starfish_debug::dim2::prelude::JointAxis::LinX;
            }
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'spring' / 'fixed' / 'revolute' / 'prismatic' / 'rope'，实际 {other:?}"
                )))
            }
        }
        // 锚点 / 接触开关统一在 GenericJoint 上设（各 builder 的链式位等价）
        if let Some(a) = args.anchor1 {
            generic.set_local_anchor1([a.0, a.1].into());
        }
        if let Some(a) = args.anchor2 {
            generic.set_local_anchor2([a.0, a.1].into());
        }
        generic.set_contacts_enabled(args.contacts_enabled.unwrap_or(false));
        if let Some(l) = args.limits {
            generic.set_limits(main_axis, [l.0, l.1]);
        }
        if let Some(v) = args.motor_velocity {
            let axis_m = main_axis;
            generic.set_motor_model(
                axis_m,
                rapier_starfish_debug::dim2::prelude::MotorModel::ForceBased,
            );
            generic.set_motor_velocity(
                axis_m,
                v.into_float() as f32,
                args.motor_factor.map(|f| f.into_float() as f32).unwrap_or(1.0),
            );
            generic.set_motor_max_force(
                axis_m,
                args.motor_max_force.map(|f| f.into_float() as f32).unwrap_or(1000.0),
            );
        }
        Ok(pack_joint(w.get().insert_impulse_joint(b1, b2, generic)))
    }

    /// remove_joint(handle) -> bool：脉冲关节移除（无效句柄 False）
    #[pymethod]
    fn remove_joint(&self, handle: u64) -> bool {
        let mut w = self.inner.borrow_mut();
        w.get().remove_impulse_joint(unpack_joint(handle)).is_some()
    }

    // ── 关节运行时改参（限位 / 马达 / 开关——不重建关节）────────────

    /// joint_bodies(handle) -> (body1, body2)：关节两端刚体句柄
    #[pymethod]
    fn joint_bodies(&self, handle: u64, vm: &VirtualMachine) -> PyResult<(u64, u64)> {
        let w = self.inner.borrow();
        let j = w
            .get_ref()
            .impulse_joints
            .get(unpack_joint(handle))
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?;
        Ok((pack_body(j.body1()), pack_body(j.body2())))
    }

    /// joint_limits(handle, axis) -> (lo, hi) | None：读该轴当前限位
    /// （axis = "lin_x" / "lin_y" / "ang_x"）
    #[pymethod]
    fn joint_limits(
        &self,
        handle: u64,
        axis: String,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(f32, f32)>> {
        let a = joint_axis_2d(&axis, vm)?;
        let w = self.inner.borrow();
        let j = w
            .get_ref()
            .impulse_joints
            .get(unpack_joint(handle))
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?;
        Ok(j.data.limits(a).map(|l| (l.min, l.max)))
    }

    /// set_joint_limits(handle, axis, lo, hi)：**运行时改限位**（门被卡住
    /// 后松限位、电梯行程切换——不用重建关节）
    #[pymethod]
    fn set_joint_limits(
        &self,
        handle: u64,
        axis: String,
        lo: ArgIntoFloat,
        hi: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let a = joint_axis_2d(&axis, vm)?;
        let mut w = self.inner.borrow_mut();
        let j = w
            .get()
            .impulse_joints
            .get_mut(unpack_joint(handle), true)
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?;
        j.data.set_limits(a, [lo.into_float() as f32, hi.into_float() as f32]);
        Ok(())
    }

    /// joint_motor(handle, axis) -> (target_vel, target_pos, max_force) | None：
    /// 读该轴马达参数（未装马达返回 None）
    #[pymethod]
    fn joint_motor(
        &self,
        handle: u64,
        axis: String,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(f32, f32, f32)>> {
        let a = joint_axis_2d(&axis, vm)?;
        let w = self.inner.borrow();
        let j = w
            .get_ref()
            .impulse_joints
            .get(unpack_joint(handle))
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?;
        Ok(j.data
            .motor(a)
            .map(|m| (m.target_vel, m.target_pos, m.max_force)))
    }

    /// set_joint_motor(handle, axis, target_vel=None, target_pos=None,
    ///                 max_force=None)：**运行时改马达**（速度模式给
    /// target_vel；位置伺服给 target_pos + 刚度/阻尼由 `stiffness` /
    /// `damping` 给）。缺省 = 该位不动（真可选，可只传前几个）
    #[pymethod]
    fn set_joint_motor(
        &self,
        handle: u64,
        axis: String,
        target_vel: OptionalOption<ArgIntoFloat>,
        target_pos: OptionalOption<ArgIntoFloat>,
        max_force: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let a = joint_axis_2d(&axis, vm)?;
        let mut w = self.inner.borrow_mut();
        let j = w
            .get()
            .impulse_joints
            .get_mut(unpack_joint(handle), true)
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?;
        // 没装过马达的先按力模式装上（否则 set_motor_* 不生效）
        if j.data.motor_model(a).is_none() {
            j.data
                .set_motor_model(a, rapier_starfish_debug::dim2::prelude::MotorModel::ForceBased);
        }
        if let Some(v) = target_vel.flatten() {
            j.data.set_motor_velocity(a, v.into_float() as f32, 1.0);
        }
        if let Some(p) = target_pos.flatten() {
            // 位置伺服（刚度 1e4 / 阻尼 1e2 = rapier 官方示例量级）
            j.data.set_motor_position(a, p.into_float() as f32, 1.0e4, 1.0e2);
        }
        if let Some(f) = max_force.flatten() {
            j.data.set_motor_max_force(a, f.into_float() as f32);
        }
        Ok(())
    }

    /// set_joint_motor_model(handle, axis, model)：马达模型——
    /// "force"（力模式，缺省）/ "acceleration"（加速度模式，质量无关）
    #[pymethod]
    fn set_joint_motor_model(
        &self,
        handle: u64,
        axis: String,
        model: String,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        use rapier_starfish_debug::dim2::prelude::MotorModel as M;
        let a = joint_axis_2d(&axis, vm)?;
        let m = match model.as_str() {
            "force" => M::ForceBased,
            "acceleration" => M::AccelerationBased,
            other => {
                return Err(vm.new_value_error(format!(
                    "model 须为 'force' / 'acceleration'，实际 {other:?}"
                )))
            }
        };
        let mut w = self.inner.borrow_mut();
        let j = w
            .get()
            .impulse_joints
            .get_mut(unpack_joint(handle), true)
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?;
        j.data.set_motor_model(a, m);
        Ok(())
    }

    /// set_joint_enabled(handle, enabled)：临时禁用/启用关节（不断开，
    /// 保留锚点与参数——"挂起抓取"这类开关）
    #[pymethod]
    fn set_joint_enabled(&self, handle: u64, enabled: bool, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let j = w
            .get()
            .impulse_joints
            .get_mut(unpack_joint(handle), true)
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?;
        j.data.set_enabled(enabled);
        Ok(())
    }

    /// is_joint_enabled(handle) -> bool
    #[pymethod]
    fn is_joint_enabled(&self, handle: u64, vm: &VirtualMachine) -> PyResult<bool> {
        let w = self.inner.borrow();
        Ok(w
            .get_ref()
            .impulse_joints
            .get(unpack_joint(handle))
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?
            .data
            .is_enabled())
    }

    /// num_joints() / num_multibody_joints()：当前关节数（脉冲关节 / 多体
    /// 关节分开数）
    #[pymethod]
    fn num_joints(&self) -> usize {
        self.inner.borrow().get_ref().impulse_joints.len()
    }

    /// num_multibody_joints() -> int
    #[pymethod]
    fn num_multibody_joints(&self) -> usize {
        self.inner.borrow().get_ref().multibody_joints.iter().count()
    }

    // ── 多体链（multibody joint）：关节按树串联，逆运动学的前提 ──────

    /// create_multibody_joint(kind, body1, body2, anchor1=, anchor2=)
    /// -> handle：多体关节（kind = "revolute" 转动铰 / "fixed" 焊接）。
    /// body1 是父、body2 是子；链根须挂在 fixed 刚体上。成环返回
    /// ValueError（rapier 拒绝非法运动链）。
    #[pymethod]
    fn create_multibody_joint(
        &self,
        args: CreateMultibodyJointArgs,
        vm: &VirtualMachine,
    ) -> PyResult<u64> {
        let mut w = self.inner.borrow_mut();
        let b1 = unpack_body(args.body1);
        let b2 = unpack_body(args.body2);
        let axis = args.axis.unwrap_or(SfFPoint(1.0, 0.0));
        let axis: Vector = [axis.0, axis.1].into();
        let mut j: rapier_starfish_debug::dim2::prelude::GenericJoint = match args.kind.as_str() {
            "revolute" => SfRevoluteJointBuilder::new().into(),
            "prismatic" => SfPrismaticJointBuilder::new(axis).into(),
            "fixed" => SfFixedJointBuilder::new().into(),
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'revolute' / 'prismatic' / 'fixed'，实际 {other:?}"
                )))
            }
        };
        if let Some(a) = args.anchor1 {
            j.set_local_anchor1([a.0, a.1].into());
        }
        if let Some(a) = args.anchor2 {
            j.set_local_anchor2([a.0, a.1].into());
        }
        j.set_contacts_enabled(args.contacts_enabled.unwrap_or(false));
        // 限位 / 马达挂在关节的自由轴上（revolute = 转角，prismatic = 位移）
        let main_axis = if args.kind == "prismatic" {
            rapier_starfish_debug::dim2::prelude::JointAxis::LinX
        } else {
            rapier_starfish_debug::dim2::prelude::JointAxis::AngX
        };
        if let Some(l) = args.limits {
            j.set_limits(main_axis, [l.0, l.1]);
        }
        if let Some(v) = args.motor_velocity {
            j.set_motor_model(
                main_axis,
                rapier_starfish_debug::dim2::prelude::MotorModel::ForceBased,
            );
            j.set_motor_velocity(
                main_axis,
                v.into_float() as f32,
                args.motor_factor.map(|f| f.into_float() as f32).unwrap_or(1.0),
            );
            j.set_motor_max_force(
                main_axis,
                args.motor_max_force.map(|f| f.into_float() as f32).unwrap_or(1000.0),
            );
        }
        let h = w
            .get()
            .insert_multibody_joint(b1, b2, j)
            .ok_or_else(|| vm.new_value_error("多体链非法（成环或父体已在别的链上）"))?;
        Ok(pack_multibody_joint(h))
    }

    /// remove_multibody_joint(handle)：多体关节移除
    #[pymethod]
    fn remove_multibody_joint(&self, handle: u64) {
        self.inner
            .borrow_mut()
            .get()
            .remove_multibody_joint(unpack_multibody_joint(handle));
    }

    /// solve_ik(body, target, angle=None, max_iters=20, damping=1.0, offset=None)
    /// ——雅可比逆运动学：把 body 所在链的该节位姿推向 target（米）。
    /// `angle` 缺省沿用该节当前朝向（只追位置）；`offset` 给出该节自系下
    /// 要落到 target 的局部点（缺省刚体原点，机械臂给指尖 `(半长, 0)`）。
    /// 位移当场应用并同步回刚体（`translation` / `rotation` 立刻可读），
    /// 无需等下一帧步进。
    #[pymethod]
    fn solve_ik(&self, args: SolveIkArgs, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let world = w.get();
        let body = unpack_body(args.body);
        // (多体索引, 链内节号)——MultibodyLinkId 是 Copy，先拷出来再取可变借用
        let Some(link_id) = world.multibody_joints.rigid_body_link(body).copied() else {
            return Err(vm.new_value_error("该刚体不在任何多体链上（先 create_multibody_joint 串联）"));
        };
        // 取链：世界与 bodies 是两个字段，分开借用不冲突
        let bodies = &world.bodies;
        let Some(mb) = world.multibody_joints.get_multibody_mut(link_id.multibody) else {
            return Err(vm.new_value_error("多体链索引失效"));
        };
        // 目标朝向：未给则保持该节当前朝向（纯位置追踪）
        let mut target_world = Vector::new(args.target.0 as f32, args.target.1 as f32);
        let offset = args.offset.map_or(Vector::new(0.0, 0.0), |o| Vector::new(o.0 as f32, o.1 as f32));
        let fixed_angle = args.angle.map(|a| a.into_float() as f32);
        let options = SfInverseKinematicsOption {
            max_iters: args.max_iters.unwrap_or(20) as usize,
            damping: args.damping.map(|d| d.into_float() as f32).unwrap_or(1.0),
            // 不给 angle 就只解位置：带上朝向约束会把"够不到的目标"锁死
            // 在当前朝向（3 个约束挤 2 个自由度，DLS 只能原地卡住）
            constrained_axes: if fixed_angle.is_some() {
                SfJointAxesMask::all()
            } else {
                SfJointAxesMask::LIN_X | SfJointAxesMask::LIN_Y
            },
            ..Default::default()
        };
        // 带 offset 时解两遍：第一遍按当前朝向反推刚体原点，第二遍用解出
        // 的朝向修正（否则指尖会偏移 ≈ |offset|·Δ角）
        let branch = mb.kinematic_branch(link_id.id);
        // 输入侧距离约束：目标超出臂展时按方向拉回可达球（`solve_ik` 的
        // 目标越远，DLS 越只能把关节一路推到限位——那是"瞎转"的起点）
        {
            let (root, reach) = chain_root_and_reach(mb, &branch, offset);
            target_world = clamp_target_to_reach(target_world, root, reach);
        }
        // 起始先把历史越限量拉回限位（修复前跑出来的姿态可能已在限位外，
        // 不先归位则第一步就与限位约束对拽）
        {
            let mut pre = SfDVector::zeros(mb.ndofs());
            let mut scratch = vec![false; mb.num_links()];
            clamp_ik_disp_to_limits(mb, &branch, pre.as_mut_slice(), &mut scratch);
            if pre.iter().any(|v| *v != 0.0) {
                mb.apply_displacements(pre.as_slice());
                mb.forward_kinematics(bodies, true);
            }
        }
        for _ in 0..if offset.x == 0.0 && offset.y == 0.0 { 1 } else { 2 } {
            let cur = mb
                .link(link_id.id)
                .map(|l| l.local_to_world().rotation.angle())
                .unwrap_or(0.0);
            let angle = fixed_angle.unwrap_or(cur);
            let (s, c) = angle.sin_cos();
            let (ox, oy) = (offset.x * c - offset.y * s, offset.x * s + offset.y * c);
            let target_pose = SfPose::new(Vector::new(target_world.x - ox, target_world.y - oy), angle);
            // 主动集重解：顶到限位的关节冻结后重解，让剩下的关节补上——
            // 否则全链在限位角落一起卡死（目标拉近也不动）
            let mut blocked = vec![false; mb.num_links()];
            for _pass in 0..4 {
                // 位移每帧重算（inverse_kinematics 覆写该向量，不累加）
                let mut disp = SfDVector::zeros(mb.ndofs());
                mb.inverse_kinematics(
                    bodies,
                    link_id.id,
                    &options,
                    &target_pose,
                    |l| !blocked[l.link_id()],
                    &mut disp,
                );
                let hit = clamp_ik_disp_to_limits(mb, &branch, disp.as_mut_slice(), &mut blocked);
                mb.apply_displacements(disp.as_slice());
                mb.forward_kinematics(bodies, true);
                if !hit {
                    break;
                }
            }
        }
        if args.damp_velocity.unwrap_or(true) {
            mb.generalized_velocity_mut().fill(0.0);
        }
        mb.update_rigid_bodies(&mut world.bodies, false);
        Ok(())
    }

    /// drain_events() -> [(kind, collider_handle1, collider_handle2), ...]：
    /// 排空自上帧以来的碰撞事件（kind = "started" | "stopped"；仅
    /// `ColliderBuilder(events=True)` 的碰撞体产生事件——传感器触发器同
    /// 此通道）。每帧调用一次，不清也不丢（通道缓冲按步累积）。
    #[pymethod]
    fn drain_events(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
        let mut out: Vec<PyObjectRef> = Vec::new();
        loop {
            let ev = match self.events_rx.borrow_mut().try_recv() {
                Ok(ev) => ev,
                Err(_) => break,
            };
            let (kind, h1, h2) = match ev {
                CollisionEvent::Started(h1, h2, _) => ("started", h1, h2),
                CollisionEvent::Stopped(h1, h2, _) => ("stopped", h1, h2),
                _ => continue,
            };
            let s: PyObjectRef = vm.ctx.new_str(kind).into();
            let a: PyObjectRef = vm.ctx.new_int(pack_collider(h1) as i64).into();
            let b: PyObjectRef = vm.ctx.new_int(pack_collider(h2) as i64).into();
            let tup: PyObjectRef = vm.new_tuple((s, a, b)).into();
            out.push(tup);
        }
        Ok(vm.ctx.new_list(out).into())
    }

    /// drain_force_events() -> [(h1, h2, 总力幅值, 最大接触力幅值)]：冲击
    /// 力事件排空（collider 须 force_events=True 开启 + force_threshold
    /// 设门槛——落体撞地伤害判定/击打反馈的判定源）。
    #[pymethod]
    fn drain_force_events(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
        let mut out: Vec<PyObjectRef> = Vec::new();
        loop {
            let ev = match self.force_rx.borrow_mut().try_recv() {
                Ok(ev) => ev,
                Err(_) => break,
            };
            let tup: PyObjectRef = vm
                .new_tuple((
                    pack_collider(ev.collider1) as i64,
                    pack_collider(ev.collider2) as i64,
                    ev.total_force_magnitude as f64,
                    ev.max_force_magnitude as f64,
                ))
                .into();
            out.push(tup);
        }
        Ok(vm.ctx.new_list(out).into())
    }

    /// set_collider_groups(handle, memberships, filter)：运行时改碰撞
    /// 分组（句柄取自 drain_events/force_events 事件或 insert 产物；
    /// 换阵营/临时免伤的运行时开关）。
    #[pymethod]
    fn set_collider_groups(
        &self,
        handle: u64,
        memberships: u32,
        filter: u32,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let g = InteractionGroups::new(
            SfGroup::from_bits_truncate(memberships),
            SfGroup::from_bits_truncate(filter),
            InteractionTestMode::And,
        );
        match self.inner.borrow_mut().get().colliders.get_mut(unpack_collider(handle)) {
            Some(co) => {
                co.set_collision_groups(g);
                Ok(())
            }
            None => Err(vm.new_value_error("collider 句柄无效")),
        }
    }

    /// cast_ray(origin, dir, max_toi) -> None | (collider_handle, 距离)：
    /// 射线查询（dir 非单位向量按其模长定射线长；max_toi 为 dir 模长的
    /// 倍数上限，None = 缺省 100.0——RP 方法参数无缺省，Python 侧显式传
    /// None）。⚠️ 时序契约：insert 后**须至少 step 一次**方可查询
    /// （broad_phase 时序——实测 insert 后立即查询返回 None）。
    #[pymethod]
    fn cast_ray(
        &self,
        origin: SfFPoint,
        dir: SfFPoint,
        max_toi: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f64)>> {
        let w = self.inner.borrow();
        let ray = SfRay::new([origin.0, origin.1].into(), [dir.0, dir.1].into());
        let max = max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(100.0);
        Ok(w.get_ref()
            .cast_ray(&ray, max, true, QueryFilter::default())
            .map(|(ch, toi)| (pack_collider(ch), toi as f64)))
    }

    /// cast_ray_filtered(origin, dir, max_toi=None, filter="default") ->
    /// None | (handle, 距离)：带过滤的射线——filter 收 "default" /
    /// "only_fixed" / "exclude_dynamic" / "only_dynamic" / "exclude_sensors"
    /// （相机避障只撞静态 = only_fixed，触发器不挡射线 = exclude_sensors）
    #[pymethod]
    fn cast_ray_filtered(
        &self,
        origin: SfFPoint,
        dir: SfFPoint,
        max_toi: OptionalOption<ArgIntoFloat>,
        filter: String,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f64)>> {
        let f = match filter.as_str() {
            "default" => QueryFilter::default(),
            "only_fixed" => QueryFilter::only_fixed(),
            "exclude_dynamic" => QueryFilter::exclude_dynamic(),
            "only_dynamic" => QueryFilter::only_dynamic(),
            "exclude_sensors" => QueryFilter::default().exclude_sensors(),
            other => {
                return Err(vm.new_value_error(format!(
                    "filter 未识别：{other:?}（default/only_fixed/exclude_dynamic/only_dynamic/exclude_sensors）"
                )));
            }
        };
        let w = self.inner.borrow();
        let ray = SfRay::new([origin.0, origin.1].into(), [dir.0, dir.1].into());
        let max = max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(100.0);
        Ok(w.get_ref()
            .cast_ray(&ray, max, true, f)
            .map(|(ch, toi)| (pack_collider(ch), toi as f64)))
    }

    /// set_voxel(collider, i, j, add)：体素形状**原位编辑**（ground dig /
    /// 建造——collider 的 modified 脏标记自动生效，下一步 step 即刷新
    /// broadphase/narrowphase）。add = 填充(True)/移除(False)；
    /// 非体素形状（kind="voxels"）报错
    #[pymethod]
    fn set_voxel(
        &self,
        collider: u64,
        i: i64,
        j: i64,
        add: bool,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let co = w
            .get()
            .colliders
            .get_mut(unpack_collider(collider))
            .ok_or_else(|| vm.new_value_error("set_voxel: collider 不存在"))?;
        match co.shape_mut().as_voxels_mut() {
            Some(v) => {
                v.set_voxel(SfIVector2::new(i as i32, j as i32), add);
                Ok(())
            }
            None => Err(vm.new_value_error("set_voxel: collider 非体素形状（kind=\"voxels\"）")),
        }
    }

    /// cast_ray_voxel(origin, dir, max_toi=None) -> None | (collider, toi,
    /// normal, voxel_key, voxel_center)：**体素专用射线**（ground dig 准星
    /// ——只认体素形状，命中即映射到具体格 + 世界系格中心；普通
    /// cast_ray 只会给你 collider，挖哪一格要自己算）
    #[pymethod]
    fn cast_ray_voxel(
        &self,
        origin: SfFPoint,
        dir: SfFPoint,
        max_toi: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f64, (f64, f64), (i64, i64), (f64, f64))>> {
        let w = self.inner.borrow();
        let ray = SfRay::new([origin.0, origin.1].into(), [dir.0, dir.1].into());
        let max = max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(100.0);
        let filter = QueryFilter {
            predicate: Some(&|_, co: &SfCollider2| co.shape().as_voxels().is_some()),
            ..Default::default()
        };
        let q = w.get_ref().broad_phase.as_query_pipeline(
            w.get_ref().narrow_phase.query_dispatcher(),
            &w.get_ref().bodies,
            &w.get_ref().colliders,
            filter,
        );
        if let Some((ch, hit)) = q.cast_ray_and_get_normal(&ray, max, true) {
            let co = &w.get_ref().colliders[ch];
            if let Some(v) = co.shape().as_voxels() {
                // 与 3D 同款：voxel 标识取 hit.subshape（flat_id），
                // hit.feature 只是该格 AABB 的面 id
                if let Some(key) = v.voxel_at_flat_id(hit.subshape as u32) {
                    let pos = co.position();
                    let center = pos.rotation * v.voxel_center(key) + pos.translation;
                    let n = hit.normal;
                    return Ok(Some((
                        pack_collider(ch),
                        hit.time_of_impact as f64,
                        (n.x as f64, n.y as f64),
                        (key.x as i64, key.y as i64),
                        (center.x as f64, center.y as f64),
                    )));
                }
            }
        }
        Ok(None)
    }

    /// intersection_pair(h1, h2) -> bool：两碰撞体当前是否相交
    #[pymethod]
    fn intersection_pair(&self, h1: u64, h2: u64, vm: &VirtualMachine) -> PyResult<bool> {
        let w = self.inner.borrow();
        Ok(w.get_ref()
            .intersection_pair(unpack_collider(h1), unpack_collider(h2))
            .is_some())
    }

    // ── 碰撞体运行时读写 ──────────────────────────────────────────

    /// set_collider_friction(handle, coefficient)：改摩擦系数（冰面/粘地）
    #[pymethod]
    fn set_collider_friction(
        &self,
        handle: u64,
        coefficient: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .colliders
            .get_mut(unpack_collider(handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .set_friction(coefficient.into_float() as f32);
        Ok(())
    }

    /// set_collider_restitution(handle, coefficient)：改弹性（0 = 不弹，
    /// 1 = 完全弹性）
    #[pymethod]
    fn set_collider_restitution(
        &self,
        handle: u64,
        coefficient: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .colliders
            .get_mut(unpack_collider(handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .set_restitution(coefficient.into_float() as f32);
        Ok(())
    }

    /// set_collider_density(handle, density)：改密度（质量随体积重算）
    #[pymethod]
    fn set_collider_density(
        &self,
        handle: u64,
        density: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .colliders
            .get_mut(unpack_collider(handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .set_density(density.into_float() as f32);
        Ok(())
    }

    /// set_collider_sensor(handle, sensor)：运行时切传感器
    /// （拾取判定区临时启用/关闭）
    #[pymethod]
    fn set_collider_sensor(
        &self,
        handle: u64,
        sensor: bool,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .colliders
            .get_mut(unpack_collider(handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .set_sensor(sensor);
        Ok(())
    }

    /// is_sensor(collider_handle) -> bool
    #[pymethod]
    fn is_sensor(&self, collider_handle: u64, vm: &VirtualMachine) -> PyResult<bool> {
        let w = self.inner.borrow();
        Ok(w.get_ref()
            .colliders
            .get(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .is_sensor())
    }

    /// collider_translation(collider_handle) -> (x, y)：碰撞体世界位置
    /// （挂在刚体上时 = 刚体位姿 ⊕ 局部偏移）
    #[pymethod]
    fn collider_translation(&self, collider_handle: u64, vm: &VirtualMachine) -> PyResult<(f32, f32)> {
        let w = self.inner.borrow();
        let t = w
            .get_ref()
            .colliders
            .get(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .translation();
        Ok((t.x, t.y))
    }

    /// collider_aabb(collider_handle) -> (minx, miny, maxx, maxy)：世界系包围盒
    /// （视野剔除/范围技判定）
    #[pymethod]
    fn collider_aabb(
        &self,
        collider_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<(f32, f32, f32, f32)> {
        let w = self.inner.borrow();
        let aabb = w
            .get_ref()
            .colliders
            .get(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .compute_aabb();
        Ok((aabb.mins.x, aabb.mins.y, aabb.maxs.x, aabb.maxs.y))
    }

    /// collider_body(collider_handle) -> body_handle | None：反查所属刚体
    /// （事件里的碰撞体 → 是哪个物体）
    #[pymethod]
    fn collider_body(&self, collider_handle: u64, vm: &VirtualMachine) -> PyResult<Option<u64>> {
        let w = self.inner.borrow();
        Ok(w.get_ref()
            .colliders
            .get(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .parent()
            .map(pack_body))
    }

    /// collider_rotation(collider_handle) -> float：碰撞体世界转角（弧度；
    /// 挂在刚体上 = 刚体转角 ⊕ 局部转角）
    #[pymethod]
    fn collider_rotation(&self, collider_handle: u64, vm: &VirtualMachine) -> PyResult<f32> {
        let w = self.inner.borrow();
        Ok(w
            .get_ref()
            .colliders
            .get(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .rotation()
            .angle())
    }

    /// set_collider_translation(collider_handle, (x, y))：**只挪碰撞体**
    /// （刚体不动）——脚底碰撞盒微调、复合形状摆位
    #[pymethod]
    fn set_collider_translation(
        &self,
        collider_handle: u64,
        translation: SfFPoint,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .colliders
            .get_mut(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .set_translation(Vector::new(translation.0, translation.1));
        Ok(())
    }

    /// set_collider_rotation(collider_handle, angle)：只转碰撞体（局部角）
    #[pymethod]
    fn set_collider_rotation(
        &self,
        collider_handle: u64,
        angle: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .colliders
            .get_mut(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .set_rotation(rapier_starfish_debug::dim2::prelude::Rotation::new(angle.into_float() as f32));
        Ok(())
    }

    /// set_collider_shape(collider_handle, builder)：**换形状但保留句柄**
    /// （剑挥到一半变盾、可变形的怪——builder 不消费，可复用）。
    /// 质量属性随之刷新；碰撞体在刚体上的局部位姿保持
    #[pymethod]
    fn set_collider_shape(
        &self,
        collider_handle: u64,
        builder: PyRef<PyColliderBuilder>,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let probe = {
            let b = builder.builder.borrow();
            b.as_ref()
                .ok_or_else(|| vm.new_value_error("ColliderBuilder 已被消费"))?
                .build()
        };
        let shared = probe.shared_shape().clone();
        let mut w = self.inner.borrow_mut();
        w.get()
            .colliders
            .get_mut(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .set_shape(shared);
        Ok(())
    }

    // ── 查询面（rapier QueryPipeline：射线 / 形状扫掠 / 点投影 / 接触流形）──
    /// cast_ray_and_get_normal(origin, dir, max_toi) -> None | (handle, 距离,
    /// 法线x, 法线y)：带表面法线的射线查询（墙面贴附/反弹方向）
    #[pymethod]
    fn cast_ray_and_get_normal(
        &self,
        origin: SfFPoint,
        dir: SfFPoint,
        max_toi: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f64, f32, f32)>> {
        let w = self.inner.borrow();
        let ray = SfRay::new([origin.0, origin.1].into(), [dir.0, dir.1].into());
        let max = max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(100.0);
        Ok(w.get_ref()
            .cast_ray_and_get_normal(&ray, max, true, QueryFilter::default())
            .map(|(ch, hit)| (pack_collider(ch), hit.time_of_impact as f64, hit.normal.x, hit.normal.y)))
    }

    /// cast_shape(pos, vel, shape, angle=0, max_toi=1.0) -> None | (handle,
    /// 距离, 法线x, 法线y)：形状扫掠（子弹/角色胶囊的贴地判定——比射线
    /// 粗，但不会从细缝漏过）。`shape` 直接给一个 ColliderBuilder（形状
    /// 参数同 insert；builder 不被消费，可重复用）
    #[pymethod]
    fn cast_shape(
        &self,
        pos: SfFPoint,
        vel: SfFPoint,
        shape: PyRef<PyColliderBuilder>,
        angle: OptionalOption<ArgIntoFloat>,
        max_toi: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f64, f32, f32)>> {
        // builder 不消费：就地造一个临时 Collider 只为取形状（SharedShape 可克隆）
        let probe = {
            let b = shape.builder.borrow();
            b.as_ref()
                .ok_or_else(|| vm.new_value_error("ColliderBuilder 已被消费"))?
                .build()
        };
        let shared = probe.shared_shape().clone();
        let w = self.inner.borrow();
        let pose = SfPose::new(
            Vector::new(pos.0, pos.1),
            angle.flatten().map(|a| a.into_float() as f32).unwrap_or(0.0),
        );
        let options = rapier_starfish_debug::dim2::prelude::ShapeCastOptions {
            max_time_of_impact: max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(1.0),
            ..Default::default()
        };
        Ok(w.get_ref()
            .cast_shape(&pose, Vector::new(vel.0, vel.1), &*shared, options, QueryFilter::default())
            .map(|(ch, hit)| {
                (
                    pack_collider(ch),
                    hit.time_of_impact as f64,
                    hit.normal1.x,
                    hit.normal1.y,
                )
            }))
    }

    /// project_point(point, max_dist) -> None | (handle, x, y, inside)：
    /// 最近点投影（寻路/贴墙/最近敌人）
    #[pymethod]
    fn project_point(
        &self,
        point: SfFPoint,
        max_dist: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f32, f32, bool)>> {
        let w = self.inner.borrow();
        let max = max_dist.flatten().map(|m| m.into_float() as f32).unwrap_or(f32::MAX);
        Ok(w.get_ref()
            .project_point(Vector::new(point.0, point.1), max, true, QueryFilter::default())
            .map(|(ch, proj)| (pack_collider(ch), proj.point.x, proj.point.y, proj.is_inside)))
    }

    /// intersect_point(point) -> [collider_handle, ...]：包含该点的所有碰撞体
    /// （点选/多层命中）
    #[pymethod]
    fn intersect_point(&self, point: SfFPoint, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let hits: Vec<PyObjectRef> = w
            .get_ref()
            .intersect_point(Vector::new(point.0, point.1), QueryFilter::default())
            .map(|(ch, _)| vm.ctx.new_int(pack_collider(ch) as i64).into())
            .collect();
        Ok(vm.ctx.new_list(hits).into())
    }

    /// contact_pair(h1, h2) -> [(px, py, nx, ny, 深度), ...]：两碰撞体的接触
    /// 流形（世界系接触点 + 法线 + 穿透深度；斜坡法线/踩点位置都在这儿）。
    /// 未接触返回空表
    #[pymethod]
    fn contact_pair(&self, h1: u64, h2: u64, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let Some(pair) = w
            .get_ref()
            .contact_pair(unpack_collider(h1), unpack_collider(h2))
        else {
            return Ok(vm.ctx.new_list(Vec::new()).into());
        };
        let c1 = unpack_collider(h1);
        let pos1 = w
            .get_ref()
            .colliders
            .get(c1)
            .map(|c| *c.position())
            .unwrap_or_default();
        let mut pts: Vec<PyObjectRef> = Vec::new();
        for m in pair.manifolds() {
            let n = m.data.normal;
            for p in m.points.iter() {
                let w1 = pos1 * p.local_p1;
                let obj: PyObjectRef = vm
                    .new_tuple((w1.x, w1.y, n.x, n.y, -p.dist))
                    .into();
                pts.push(obj);
            }
        }
        Ok(vm.ctx.new_list(pts).into())
    }

    /// contact_pairs() -> [(h1, h2, [(px, py, nx, ny, 深度), ...]), ...]：
    /// **当前所有接触对**（全局受力统计 / 落脚点扫描 / 接触音效批处理）。
    /// 只含有实际接触点的对；传感器对也在内（`is_sensor` 自筛）
    #[pymethod]
    fn contact_pairs(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let colliders = &w.get_ref().colliders;
        let mut out: Vec<PyObjectRef> = Vec::new();
        for pair in w.get_ref().contact_pairs() {
            if pair.manifolds().is_empty() {
                continue;
            }
            let (h1, h2) = (pair.collider1, pair.collider2);
            let pos1 = colliders.get(h1).map(|c| *c.position()).unwrap_or_default();
            let mut pts: Vec<PyObjectRef> = Vec::new();
            for m in pair.manifolds() {
                let n = m.data.normal;
                for p in m.points.iter() {
                    let wp = pos1 * p.local_p1;
                    pts.push(vm.new_tuple((wp.x, wp.y, n.x, n.y, -p.dist)).into());
                }
            }
            out.push(
                vm.new_tuple((pack_collider(h1), pack_collider(h2), vm.ctx.new_list(pts)))
                    .into(),
            );
        }
        Ok(vm.ctx.new_list(out).into())
    }

    /// contact_pairs_with(collider_handle) -> 同 contact_pairs 但只含该碰撞体
    /// 参与的对（脚下踩着什么 / 手上抓着什么）
    #[pymethod]
    fn contact_pairs_with(&self, collider_handle: u64, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let colliders = &w.get_ref().colliders;
        let target = unpack_collider(collider_handle);
        let mut out: Vec<PyObjectRef> = Vec::new();
        for pair in w.get_ref().contact_pairs() {
            let (h1, h2) = (pair.collider1, pair.collider2);
            if h1 != target && h2 != target {
                continue;
            }
            if pair.manifolds().is_empty() {
                continue;
            }
            let pos1 = colliders.get(h1).map(|c| *c.position()).unwrap_or_default();
            let mut pts: Vec<PyObjectRef> = Vec::new();
            for m in pair.manifolds() {
                let n = m.data.normal;
                for p in m.points.iter() {
                    let wp = pos1 * p.local_p1;
                    pts.push(vm.new_tuple((wp.x, wp.y, n.x, n.y, -p.dist)).into());
                }
            }
            out.push(
                vm.new_tuple((pack_collider(h1), pack_collider(h2), vm.ctx.new_list(pts)))
                    .into(),
            );
        }
        Ok(vm.ctx.new_list(out).into())
    }

    /// intersect_shape(pos, shape, angle=None) -> [collider_handle, ...]：
    /// **形状重叠查询**（不用扫掠——"这一片区域站着谁"、爆炸范围判定、
    /// 放置物是否撞墙）。`shape` 给 ColliderBuilder，不消费
    #[pymethod]
    fn intersect_shape(
        &self,
        pos: SfFPoint,
        shape: PyRef<PyColliderBuilder>,
        angle: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<PyObjectRef> {
        let probe = {
            let b = shape.builder.borrow();
            b.as_ref()
                .ok_or_else(|| vm.new_value_error("ColliderBuilder 已被消费"))?
                .build()
        };
        let shared = probe.shared_shape().clone();
        let w = self.inner.borrow();
        let pose = SfPose::new(
            Vector::new(pos.0, pos.1),
            angle.flatten().map(|a| a.into_float() as f32).unwrap_or(0.0),
        );
        let hits: Vec<PyObjectRef> = w
            .get_ref()
            .intersect_shape(pose, &*shared, QueryFilter::default())
            .map(|(ch, _)| vm.ctx.new_int(pack_collider(ch) as i64).into())
            .collect();
        Ok(vm.ctx.new_list(hits).into())
    }

    /// alpha() -> float：渲染插值系数（0..1，距上一步的进度——把位姿在
    /// 前后两帧之间插值，60Hz 物理跑在 144Hz 屏幕上才不抖）
    #[pymethod]
    fn alpha(&self) -> f32 {
        self.inner.borrow().alpha()
    }

    /// num_bodies() / num_colliders()：当前存活的刚体 / 碰撞体数
    #[pymethod]
    fn num_bodies(&self) -> usize {
        self.inner.borrow().get_ref().bodies.len()
    }

    /// num_colliders() -> int
    #[pymethod]
    fn num_colliders(&self) -> usize {
        self.inner.borrow().get_ref().colliders.len()
    }

    /// set_solver_iterations(n)：约束求解迭代次数（缺省 4；调高更稳更慢
    /// ——堆叠/长链抖的时候先动这个）
    #[pymethod]
    fn set_solver_iterations(&self, n: u32) {
        self.inner
            .borrow_mut()
            .get()
            .integration_parameters
            .num_solver_iterations = n as usize;
    }

    // ── 质量属性 / 刚体开关 ────────────────────────────────────────

    /// center_of_mass(body) -> (x, y)：世界系质心（施力点/重心可视化；
    /// 与 translation 不同——复合形状质心不在几何中心）
    #[pymethod]
    fn center_of_mass(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<(f32, f32)> {
        let w = self.inner.borrow();
        let c = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?
            .center_of_mass();
        Ok((c.x, c.y))
    }

    /// set_additional_mass(body, mass)：改附加质量（载货/卸货、受击变重）。
    /// rapier 无读取口——想知道总重读 `mass(body)`
    #[pymethod]
    fn set_additional_mass(
        &self,
        body_handle: u64,
        mass: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?
            .set_additional_mass(mass.into_float() as f32, true);
        Ok(())
    }

    /// recompute_mass(body)：按当前全部碰撞体重新计算质量属性
    /// （换了碰撞体形状/密度后调用；set_collider_shape 已自动刷新）
    #[pymethod]
    fn recompute_mass(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let inner = w.get();
        inner
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?
            .recompute_mass_properties_from_colliders(&inner.colliders);
        Ok(())
    }

    /// dominance_group(body) -> int：支配组（同组大压小；-127..127）
    #[pymethod]
    fn dominance_group(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<i8> {
        let w = self.inner.borrow();
        Ok(w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?
            .dominance_group())
    }

    /// set_dominance_group(body, group)：改支配组（玩家推得动箱子，箱子
    /// 推不动玩家 = 组号差）
    #[pymethod]
    fn set_dominance_group(
        &self,
        body_handle: u64,
        group: i32,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let g = group.clamp(-127, 127) as i8;
        let mut w = self.inner.borrow_mut();
        w.get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?
            .set_dominance_group(g);
        Ok(())
    }

    /// set_enabled(body, enabled)：整块刚体临时失效（掉线单位/隐藏平台——
    /// 不再参与碰撞与积分，位姿保留）
    #[pymethod]
    fn set_enabled(&self, body_handle: u64, enabled: bool, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?
            .set_enabled(enabled);
        Ok(())
    }

    /// is_enabled(body) -> bool
    #[pymethod]
    fn is_enabled(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<bool> {
        let w = self.inner.borrow();
        Ok(w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?
            .is_enabled())
    }
}

/// CharacterController(offset=0.02, up=(0, 1), max_slope_climb_angle=0.785,
///                    min_slope_slide_angle=0.523, slide=True,
///                    snap_to_ground=None, autostep=None) 收参
#[derive(FromArgs)]
pub(crate) struct CharacterControllerArgs {
    /// 皮肤厚度（米；离地判定的容差，缺省 0.02）
    #[pyarg(any, optional)]
    pub(crate) offset: Option<ArgIntoFloat>,
    /// 上方向（缺省 (0, 1)）
    #[pyarg(any, optional)]
    pub(crate) up: Option<SfFPoint>,
    /// 可攀爬的最大坡度（弧度；缺省 45°）
    #[pyarg(any, optional)]
    pub(crate) max_slope_climb_angle: Option<ArgIntoFloat>,
    /// 开始下滑的最小坡度（弧度；缺省 30°）
    #[pyarg(any, optional)]
    pub(crate) min_slope_slide_angle: Option<ArgIntoFloat>,
    /// 贴墙滑动（缺省 true——撞墙后沿墙滑而不是卡住）
    #[pyarg(any, optional)]
    pub(crate) slide: Option<bool>,
    /// 下台阶吸附距离（米；缺省关闭——> 0 时下坡不会腾空）
    #[pyarg(any, optional)]
    pub(crate) snap_to_ground: Option<ArgIntoFloat>,
    /// 自动上台阶 (max_height, min_width)（米；缺省关闭）
    #[pyarg(any, optional)]
    pub(crate) autostep: Option<SfFPoint>,
}

impl Constructor for PyCharacterController {
    type Args = CharacterControllerArgs;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        _vm: &VirtualMachine,
    ) -> PyResult<Self> {
        use rapier_starfish_debug::dim2::prelude::CharacterLength;
        let mut c =
            rapier_starfish_debug::dim2::prelude::KinematicCharacterController::default();
        if let Some(o) = args.offset {
            c.offset = CharacterLength::Absolute(o.into_float() as f32);
        }
        if let Some(u) = args.up {
            c.up = [u.0, u.1].into();
        }
        if let Some(a) = args.max_slope_climb_angle {
            c.max_slope_climb_angle = a.into_float() as f32;
        }
        if let Some(a) = args.min_slope_slide_angle {
            c.min_slope_slide_angle = a.into_float() as f32;
        }
        if let Some(s) = args.slide {
            c.slide = s;
        }
        if let Some(d) = args.snap_to_ground {
            c.snap_to_ground = Some(CharacterLength::Absolute(d.into_float() as f32));
        }
        if let Some(SfFPoint(h, w)) = args.autostep {
            c.autostep = Some(
                rapier_starfish_debug::dim2::prelude::CharacterAutostep {
                    max_height: CharacterLength::Absolute(h),
                    min_width: CharacterLength::Absolute(w),
                    include_dynamic_bodies: true,
                },
            );
        }
        Ok(Self {
            inner: RefCell::new(c),
        })
    }
}

#[pyclass(with(Constructor))]
impl PyCharacterController {
    /// move_and_slide(world, collider_handle, (dx, dy), dt=None)
    /// -> (applied_dx, applied_dy, grounded)：用角色碰撞体的形状做扫掠
    /// 解算——给出**实际能走多远**（撞墙被截断、上坡贴地、下坡吸附）。
    /// 调用方拿到位移自己写回：`set_next_kinematic_translation(pos + applied)`
    /// 才是速度语义的移动（直接 set_translation 是瞬移，推不动别人）。
    #[pymethod]
    fn move_and_slide(
        &self,
        world: PyRef<PyPhysicsWorld>,
        collider_handle: u64,
        desired: SfFPoint,
        dt: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<(f32, f32, bool)> {
        let guard = world.inner.borrow();
        let w = guard.get_ref();
        let co = w
            .colliders
            .get(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?;
        let shape = co.shared_shape().clone();
        let pos = *co.position();
        let queries = w.query_pipeline();
        let movement = self.inner.borrow().move_shape(
            dt.flatten().map(|d| d.into_float() as f32).unwrap_or(1.0 / 60.0),
            &queries,
            &*shape,
            &pos,
            Vector::new(desired.0, desired.1),
            |_| {},
        );
        Ok((
            movement.translation.x,
            movement.translation.y,
            movement.grounded,
        ))
    }

    /// set_up((x, y))：改上方向（缺省 (0, 1)——重力朝上时用）
    #[pymethod]
    fn set_up(&self, up: SfFPoint) {
        self.inner.borrow_mut().up = [up.0, up.1].into();
    }
}

#[pyclass(with(Constructor))]
impl PyDebugDraw {
    /// set_mode(collider_shapes=, contacts=, joints=, aabbs=, axes=)
    /// ——运行期改渲染内容位（只更新给出的位）
    #[pymethod]
    fn set_mode(&self, args: DebugDrawArgs) {
        let mut d = self.inner.borrow_mut();
        let base = d.pipeline().mode;
        d.pipeline().mode = mode_from_args(&args, base);
    }
}

#[pyclass(with(Constructor))]
impl PyLineSink {
    /// line_count() -> int：当前线段数（collect 后有效）
    #[pymethod]
    fn line_count(&self) -> u64 {
        self.inner.borrow().line_count() as u64
    }

    /// is_empty() -> bool
    #[pymethod]
    fn is_empty(&self) -> bool {
        self.inner.borrow().is_empty()
    }

    /// clear()：清空缓冲（保 capacity）
    #[pymethod]
    fn clear(&self) {
        self.inner.borrow_mut().clear();
    }
}

impl Constructor for PyLineSink {
    type Args = ();

    fn py_new(
        _cls: &Py<PyType>,
        _args: Self::Args,
        _vm: &VirtualMachine,
    ) -> PyResult<Self> {
        Ok(Self {
            inner: RefCell::new(SfLineSink::new()),
        })
    }
}

#[pyclass(with(Constructor))]
impl PyDebugLinesRenderer {
    /// set_mvp(mat4)：**显式 MVP 直写**（2D 线框对齐原语，2026-11-18
    /// ——米世界系任意相机矩阵（如 game_camera_ortho 的 mvp()），与主
    /// 管线同矩阵绝对对齐；优先级最高覆盖 follow_global——每帧
    /// set_mvp = 每帧跟随）。v3.1：ppm 正交兜底退役（旧第三态 = 米域
    /// 隐式兜底，与"无相机 = NDC"定约矛盾——未 set_mvp 时恒为
    /// present_fit × Camera::ndc_mvp，2026-12-03 会话相机退役）。
    #[pymethod]
    fn set_mvp(&self, m: PyRef<crate::rpy::pygame::math::math::PyMat4>) {
        *self.explicit_mvp.borrow_mut() = Some((*m).clone());
        for (_, st) in self.states.borrow_mut().iter_mut() {
            st.viewport = (0, 0); // 置脏 → 下次 draw_debug 重设相机
        }
    }

    /// follow_global_camera(enable=True)：切全局相机跟随（渲染架构
    /// 批次 B）——draw 前同步引擎呈现 MVP（present_fit ×
    /// Camera::ndc_mvp；2026-12-03 会话相机退役后即恒缺省域）。
    /// 注意 2D 调试线世界坐标为米：缺省像素域会让米坐标过小——请用
    /// set_mvp 显式给米域矩阵。再调 set_mvp 即接管。
    #[pymethod]
    fn follow_global_camera(&self, enable: rustpython_vm::function::OptionalOption<bool>) {
        // OptionalOption 坑族根修（2026-11-24）——见 pygame/time.rs tick 注
        self.follow_global.set(enable.flatten().unwrap_or(true));
    }
}

// ── 模块级自由函数（mods/rapier.rs 的 #[pymodule] 面委托目标）──────

/// collect(world, draw, sink)：物理状态 → 线段流（每帧渲染前调用；
/// sink 内部先清后收，零分配复用）
pub(crate) fn collect(
    world: PyRef<PyPhysicsWorld>,
    draw: PyRef<PyDebugDraw>,
    sink: PyRef<PyLineSink>,
) {
    sf_collect(
        &world.inner.borrow(),
        &mut draw.inner.borrow_mut(),
        &mut sink.inner.borrow_mut(),
    );
}

/// draw_debug(renderer, sink)（`t.draw_debug(renderer, sink)` 的本体，
/// t = `with screen.render()` 的会话对象）：会话探针 → 泛化本体（样本数
/// = 屏 MSAA）。每帧一次；2D 通道无深度附件（线管线硬契约）。
pub(crate) fn draw_debug(
    renderer: PyRef<PyDebugLinesRenderer>,
    sink: PyRef<PyLineSink>,
    vm: &VirtualMachine,
) -> PyResult<()> {
    // 会话探针先行（同 draw_ui——会话外调用先报错）
    starfish_pygame::render::session::with_screen(|_| {}).map_err(|_| {
        vm.new_type_error("draw_debug 须在 `with screen.render():` 会话块内调用（t = 会话对象）")
    })?;
    let screen = starfish_pygame::display::get_screen();
    let samples = screen.sample_count();
    let size = starfish_pygame::render::DrawTarget::size(screen);
    let gpu = starfish_pygame::render::gpu_info().ok_or_else(|| {
        vm.new_runtime_error("GPU 未就绪：须在 pygame.display.set_mode 之后调用")
    })?;
    draw_debug_generic(
        renderer,
        sink,
        samples,
        size,
        // 全局跟随 MVP 与主绘制同一映射（Screen 无会话相机 2026-12-03 →
        // NDC 恒等；letterbox 拟合由下方 fit 因子承担）
        starfish_pygame::camera::Camera::ndc_mvp().to_cols_array_2d(),
        // 显式 MVP 的组合因子（主管线 write_camera_mvp 同款——present
        // 拟合 × 脚本相机；显式矩阵须与 cam_buf 同组合才同域）
        screen.present_fit().to_cols_array_2d(),
        false,
        &gpu,
        |boxed| {
            starfish_pygame::render::session::with_screen(|pass| {
                pass.defer_overlay(boxed);
            })
            .expect("会话探针刚确认存在（同栈同步，无中途收口路径）");
        },
    )
}

/// Surface 变体（`t.draw_debug(renderer, sink)`，t = `with surf.render()`
/// 会话对象）——排程到本面 flush 收口（画中画物理动画）。样本数 = 1
/// （离屏面无 MSAA），按目标分槽自持管线。
pub(crate) fn draw_debug_on_surface(
    renderer: PyRef<PyDebugLinesRenderer>,
    sink: PyRef<PyLineSink>,
    surface: &starfish_pygame::render::Surface,
    vm: &VirtualMachine,
) -> PyResult<()> {
    let gpu = starfish_pygame::render::gpu_info().ok_or_else(|| {
        vm.new_runtime_error("GPU 未就绪：须在 pygame.display.set_mode 之后调用")
    })?;
    draw_debug_generic(
        renderer,
        sink,
        1, // 离屏：无 MSAA
        starfish_pygame::render::DrawTarget::size(surface),
        // 离屏面无 letterbox（逻辑==物理）——全局相机按表面尺寸解算
        starfish_pygame::render::pixel_ortho_mvp(
            starfish_pygame::render::DrawTarget::size(surface),
        )
        .to_cols_array_2d(),
        // 离屏面无 present 拟合（逻辑==物理）——恒等
        [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        true, // 离屏目标：管线按 Rgba8Unorm 离屏 access 建
        &gpu,
        |boxed| surface.defer_overlay(boxed),
    )
}

/// draw_debug 本体（调度泛化，批次 48）：GPU 惰性装配（**按 (样本数,
/// 目标系) 分槽**——管线按 (color_format, sample_count) 分套是 wgpu
/// 硬约束：Screen = 交换链格式 access / Surface = Rgba8Unorm 离屏
/// access）+ 相机跟随（viewport 脏置）→ 经 schedule 排程（Screen =
/// present 收口 / Surface = flush 收口）。
fn draw_debug_generic(
    renderer: PyRef<PyDebugLinesRenderer>,
    sink: PyRef<PyLineSink>,
    samples: u32,
    size: (u32, u32),
    follow_mvp: [[f32; 4]; 4],
    present_fit: [[f32; 4]; 4],
    offscreen: bool,
    gpu: &starfish_pygame::render::GpuInfo,
    schedule: impl FnOnce(Box<dyn FnOnce(&mut starfish_pygame::render::OverlayCtx) + 'static>),
) -> PyResult<()> {
    // 按目标系选 access（离屏 Rgba8Unorm / 主屏交换链格式——同 3D）
    let access = if offscreen {
        gpu.offscreen_access.clone()
    } else {
        gpu.access.clone()
    };
    // 显式 MVP 帧内预计算（present_fit × 相机——与主管线
    // write_camera_mvp 同组合同域；裸 mvp 差一个 present 拟合 =
    // 缩放/偏移随距离发散，2026-11-18 用户实测）
    let explicit_camera = renderer.explicit_mvp.borrow().as_ref().map(|m| {
        (glam::Mat4::from_cols_array_2d(&present_fit) * m.0.get())
            .to_cols_array_2d()
    });
    {
        let mut slots = renderer.states.borrow_mut();
        let slot = match slots.iter_mut().find(|(k, _)| (k.0, k.1) == (samples, offscreen)) {
            Some(slot) => slot,
            None => {
                slots.push((
                    (samples, offscreen),
                    RendererGpu {
                        renderer: SfDebugLinesRenderer::new(&access, samples),
                        access,
                        viewport: (0, 0),
                    },
                ));
                slots.last_mut().expect("槽刚 push")
            }
        };
        let st = &mut slot.1;
        // 相机单路径（v3.1 全显式收敛）：explicit set_mvp 优先，否则
        // 恒跟随 present_fit × follow_mvp（2026-12-03 会话相机退役后
        // follow_mvp = Camera::ndc_mvp；ppm 正交兜底/follow_global 标志
        // 均退役——无例外面，每帧现算天然跟随相机变化）
        let composed = match explicit_camera {
            Some(arr) => glam::Mat4::from_cols_array_2d(&arr),
            None => glam::Mat4::from_cols_array_2d(&present_fit)
                * glam::Mat4::from_cols_array_2d(&follow_mvp),
        };
        st.renderer.set_camera_mvp(&st.access, composed.to_cols_array_2d());
    }
    // 排程（PyRef 'static——闭包持引用计数，present/flush 时段解引用载荷；
    // 主线程单线程契约下无并发借用）
    let key = (samples, offscreen);
    schedule(Box::new(move |octx| {
        let mut slots = renderer.states.borrow_mut();
        if let Some(slot) = slots.iter_mut().find(|(k, _)| *k == key) {
            // 显式 MVP 收口复写（present 前最后一刻——防中间任何覆盖；
            // composed 已在帧内预计算 move 进本闭包）
            if let Some(arr) = explicit_camera {
                // 内联相机交付（每帧一次性 buffer + 新建 bind group——数据
                // 创建即定，绕开共享相机缓冲的写入时序问题；blit 路径同款
                // 模式）。内容 = composed（present_fit × 相机，与主管线
                // write_camera_mvp 同域）。
                let bg = octx.inline_camera_bind(arr);
                slot.1
                    .renderer
                    .set_camera_mvp(&slot.1.access, arr);
                let sink_ref = sink.inner.borrow();
                octx.with_pass("rapier_debug", false, |pass| {
                    slot.1
                        .renderer
                        .draw_with(&slot.1.access, pass, &sink_ref, &bg);
                });
                return;
            }
            let sink_ref = sink.inner.borrow();
            octx.with_pass("rapier_debug", false, |pass| {
                slot.1.renderer.draw(&slot.1.access, pass, &sink_ref);
            });
        }
    }));
    Ok(())
}


