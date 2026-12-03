//! pygame_physics 3D 类面运行时——rapier-starfish-debug dim3 绑定本体
//! （3D v1，2026-10-24；与 pygame_physics 完全镜像，差异见下）。
//!
//! 维度差异（相对 pygame_physics/2D）：
//! - 相机 = look-at 透视（`set_camera_lookat(eye, target, fov_y)` 弧度；
//!   视口宽高比随屏幕尺寸自动跟随）；
//! - 通道契约**相反**：调试线叠加**必须带深度附件**（3D 线管线
//!   Depth24Plus 硬契约）——`with_pass(..., depth=true)`；
//! - rotation 收**欧拉角向量** (rx, ry, rz)（rapier 0.36 `AngVector`
//!   原生语义，dim3 官例同款）；查询 `rotation()` 返回四元数
//!   (x, y, z, w)（Python 惯例 xyzw 序）；
//! - 坐标契约：米制、y 向上、原点在视口中心（透视相机看向 target）。
//!
//! 帧序/风格定约与 2D 相同（第三方库等价物、不 pygame 化、builder 构造
//! kwargs）——见 pygame_physics/runtime.rs 文档。

use std::cell::{Cell, RefCell};
use crate::rpy::pygame::render::render::PyArray;
use std::rc::Rc;
use std::sync::Arc;

use rapier_starfish_debug::dim3::debug::render::DebugLinesRenderer as SfDebugLinesRenderer;
use rapier_starfish_debug::dim3::debug::{
    collect as sf_collect, DebugDraw as SfDebugDraw, LineSink as SfLineSink,
};
use rapier_starfish_debug::dim3::prelude::{
    ActiveEvents as SfActiveEvents3, Array2 as SfArray2, ChannelEventCollector,
    CharacterAutostep as SfAutostep3,
    CharacterLength as SfCharLen3, Collider as SfCollider, ColliderBuilder as SfColliderBuilder,
    ColliderHandle, CollisionEvent, ContactForceEvent, DebugRenderMode,
    FillMode as SfFillMode3, FixedJointBuilder as SfFixedJointBuilder3,
    GenericJoint as SfGenericJoint, Group as SfGroup, IVector as SfIVector3,
    ImpulseJointHandle, InteractionGroups, InteractionTestMode,
    InverseKinematicsOption as SfIkOption3, JointAxesMask as SfJointAxesMask3,
    JointAxis as SfJointAxis3, KinematicCharacterController as SfCharacter3,
    MotorModel as SfMotorModel3, MultibodyJointHandle,
    Pose as SfPose3, PrismaticJointBuilder as SfPrismaticJointBuilder3, QueryFilter,
    Ray as SfRay3, RevoluteJointBuilder as SfRevoluteJointBuilder3,
    RigidBodyBuilder as SfRigidBodyBuilder, RigidBodyActivation as SfRigidBodyActivation,
    RigidBodyHandle,
    RigidBodyType as SfRigidBodyType3, RopeJointBuilder as SfRopeJointBuilder3,
    ShapeCastOptions as SfShapeCastOptions3, SoftBodyBuilder as SfSoftBodyBuilder3,
    SoftBodyHandle, SphericalJointBuilder as SfSphericalJointBuilder3,
    SpringCoefficients as SfSpringCoeff3, SpringJointBuilder as SfSpringJointBuilder3,
    Vector as SfVector3, DVector as SfDVector3,
};
use rapier_starfish_debug::dim3::world::PhysicsWorld as SfPhysicsWorld;
use rustpython_derive::{FromArgs, pyclass};
use rustpython_vm::function::{ArgIntoFloat, OptionalOption};
use rustpython_vm::types::Constructor;
use rustpython_vm::{PyObjectRef, Py, PyRef, PyResult, VirtualMachine, builtins::PyType};

use crate::rpy::args::{SfFPoint3, SfFRange};
use crate::rpy::pygame_physics::{
    PyCharacterController3D, PyColliderBuilder3D, PyDebugDraw3D, PyDebugLinesRenderer3D,
    PyLineSink3D, PyPhysicsWorld3D, PyRigidBodyBuilder3D, PySoftBodyBuilder3D,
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
/// `blocked`（下一轮重解时该节冻结），否则关节一起顶死在限位角落，
/// 目标拉近后也解不出来（只会原地卡住）。
///
/// 返回是否新增了被限位拦下的自由度（调用方据此决定要不要重解）。
fn clamp_ik_disp_to_limits(
    mb: &rapier_starfish_debug::dim3::prelude::Multibody,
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
        for axis in 0..6 {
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

/// 链根锚点 + 可达半径（伸直时的最大伸距）。语义见 2D 同名函数：
/// `local_frame1` 与上一节 `local_frame2` 同在上一节刚体坐标系，差值即
/// 杆长；关节锚点世界位置 = 子体位姿 × `local_frame2`。
fn chain_root_and_reach_3d(
    mb: &rapier_starfish_debug::dim3::prelude::Multibody,
    branch: &[usize],
    offset: SfVector3,
) -> (SfVector3, f32) {
    let mut root = SfVector3::ZERO;
    let mut reach = 0.0f32;
    let mut prev_f2: Option<SfVector3> = None;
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
fn clamp_target_to_reach_3d(target: SfVector3, root: SfVector3, reach: f32) -> SfVector3 {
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

/// 轴名 → JointAxis（关节运行时改限位/马达用；3D 三平移 + 三转角）
fn joint_axis_3d(
    name: &str,
    vm: &VirtualMachine,
) -> PyResult<rapier_starfish_debug::dim3::prelude::JointAxis> {
    use rapier_starfish_debug::dim3::prelude::JointAxis as A;
    Ok(match name {
        "lin_x" | "x" => A::LinX,
        "lin_y" | "y" => A::LinY,
        "lin_z" | "z" => A::LinZ,
        "ang_x" => A::AngX,
        "ang_y" => A::AngY,
        "ang_z" => A::AngZ,
        other => {
            return Err(vm.new_value_error(format!(
                "axis 须为 'lin_x'/'lin_y'/'lin_z'/'ang_x'/'ang_y'/'ang_z'，实际 {other:?}"
            )))
        }
    })
}

/// Python 数字列（int / float 均收）→ f32 列
fn flat_floats(v: &[PyObjectRef], vm: &VirtualMachine) -> PyResult<Vec<f32>> {
    v.iter()
        .map(|o| {
            <ArgIntoFloat as rustpython_vm::TryFromObject>::try_from_object(vm, o.clone())
                .map(|a| a.into_float() as f32)
        })
        .collect()
}

/// 扁平 [x,y,z, ...] → 顶点表（长度须为 3 的倍数）
fn flat_vertices_3d(v: &[PyObjectRef], vm: &VirtualMachine) -> PyResult<Vec<SfVector3>> {
    if v.len() % 3 != 0 {
        return Err(vm.new_value_error("vertices 长度须为 3 的倍数（扁平 xyz）"));
    }
    let f = flat_floats(v, vm)?;
    Ok(f.chunks_exact(3)
        .map(|p| SfVector3::new(p[0], p[1], p[2]))
        .collect())
}

/// 扁平三角索引 → [[i,j,k], ...]（长度须为 3 的倍数）
fn flat_tris_3d(v: &[u32], vm: &VirtualMachine) -> PyResult<Vec<[u32; 3]>> {
    if v.is_empty() || v.len() % 3 != 0 {
        return Err(vm.new_value_error("indices 长度须为 3 的倍数（扁平三角索引）"));
    }
    Ok(v.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect())
}

// ── 收参结构体（构造 kwargs）────────────────────────────────────

/// PhysicsWorld(gravity=(0, -9.81, 0), dt=1/60)
#[derive(FromArgs)]
pub(crate) struct PhysicsWorldArgs {
    /// 重力（米/秒²；y 向上为正）
    #[pyarg(any, optional)]
    pub(crate) gravity: Option<SfFPoint3>,
    /// 固定步长（秒；缺省 1/60）
    #[pyarg(any, optional)]
    pub(crate) dt: Option<ArgIntoFloat>,
}

impl Constructor for PyPhysicsWorld3D {
    type Args = PhysicsWorldArgs;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        _vm: &VirtualMachine,
    ) -> PyResult<Self> {
        let g = args.gravity.unwrap_or(SfFPoint3(0.0, -9.81, 0.0));
        let mut world = SfPhysicsWorld::new([g.0, g.1, g.2]);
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
///                  rotation=欧拉角向量, linvel=, angvel=, can_sleep=True,
///                  linear_damping=, angular_damping=, ccd_enabled=,
///                  lock_rotations=)
#[derive(FromArgs)]
pub(crate) struct RigidBodyBuilderArgs {
    #[pyarg(any)]
    pub(crate) kind: String,
    #[pyarg(any, optional)]
    pub(crate) translation: Option<SfFPoint3>,
    /// 欧拉角向量 (rx, ry, rz) 弧度（rapier 0.36 AngVector 原生语义）
    #[pyarg(any, optional)]
    pub(crate) rotation: Option<SfFPoint3>,
    #[pyarg(any, optional)]
    pub(crate) linvel: Option<SfFPoint3>,
    #[pyarg(any, optional)]
    pub(crate) angvel: Option<SfFPoint3>,
    #[pyarg(any, optional)]
    pub(crate) can_sleep: Option<bool>,
    /// 线性阻尼（缺省 0）
    #[pyarg(any, optional)]
    pub(crate) linear_damping: Option<ArgIntoFloat>,
    /// 角阻尼
    #[pyarg(any, optional)]
    pub(crate) angular_damping: Option<ArgIntoFloat>,
    /// 连续碰撞检测（高速穿墙防线）
    #[pyarg(any, optional)]
    pub(crate) ccd_enabled: Option<bool>,
    /// 锁定全部旋转（3D = 姿态四元数冻结——方向固定物体）
    #[pyarg(any, optional)]
    pub(crate) lock_rotations: Option<bool>,
}

impl Constructor for PyRigidBodyBuilder3D {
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
            b = b.translation([t.0, t.1, t.2].into());
        }
        if let Some(r) = args.rotation {
            b = b.rotation([r.0, r.1, r.2].into());
        }
        if let Some(v) = args.linvel {
            b = b.linvel([v.0, v.1, v.2].into());
        }
        if let Some(w) = args.angvel {
            b = b.angvel([w.0, w.1, w.2].into());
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

/// ColliderBuilder(kind="cuboid"|"ball", 半尺寸/半径, friction=,
///                 restitution=, density=, sensor=, translation=)
#[derive(FromArgs)]
pub(crate) struct ColliderBuilderArgs {
    /// "cuboid"（hx/hy/hz 半尺寸）/ "ball"（radius）/ "capsule"
    /// （half_height + radius，纵轴 y）/ "capsule_x" / "capsule_z"（同参，
    /// 纵轴换 x / z）/ "cylinder" / "cone"（half_height + radius）/
    /// "segment"（vertices 两端点）/ "triangle"（vertices 三顶点；给
    /// border_radius 即圆角三角）/ "trimesh"（vertices 扁平 xyz + indices
    /// 扁平三角索引）/ "polyline"（vertices + 可选 indices）/
    /// "convex_hull"（vertices 点集取凸包；给 border_radius 即圆角）/
    /// "convex_mesh"（vertices + indices，凸网格）/ "round_cuboid" /
    /// "round_cylinder" / "round_cone"（同参 + border_radius）/
    /// "heightfield"（heights n×n + scale 单元格尺寸）/
    /// "compound"（parts=[ColliderBuilder3D, ...] 复合形状）/
    /// "voxels"（voxel_size 立方边长 + voxels 扁平格子坐标）/ 
    /// "voxelized_mesh"（trimesh 体素化——vertices/indices/voxel_size/
    /// fill_mode="surface"|"flood_fill"）
    #[pyarg(any)]
    pub(crate) kind: String,
    #[pyarg(any, optional)]
    pub(crate) hx: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) hy: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) hz: Option<ArgIntoFloat>,
    #[pyarg(any, optional)]
    pub(crate) radius: Option<ArgIntoFloat>,
    /// capsule / cylinder / cone 半高（纵轴 y）
    #[pyarg(any, optional)]
    pub(crate) half_height: Option<ArgIntoFloat>,
    /// trimesh 顶点（扁平 [x,y,z, ...]）
    #[pyarg(any, optional)]
    pub(crate) vertices: Option<Vec<PyObjectRef>>,
    /// trimesh 三角索引（扁平 [i0,i1,i2, ...]，长度须为 3 的倍数）
    #[pyarg(any, optional)]
    pub(crate) indices: Option<Vec<u32>>,
    /// 圆角半径（米；"round_cuboid" / "round_cylinder" / "round_cone" /
    /// "round_triangle" / "round_convex_hull" 用）
    #[pyarg(any, optional)]
    pub(crate) border_radius: Option<ArgIntoFloat>,
    /// heightfield 逐格高度（米；行优先，长度须为完全平方数 n×n）
    #[pyarg(any, optional)]
    pub(crate) heights: Option<Vec<PyObjectRef>>,
    /// heightfield 单元格尺寸 (dx, dy, dz)（米；y = 高度方向缩放）
    #[pyarg(any, optional)]
    pub(crate) scale: Option<SfFPoint3>,
    /// compound 子碰撞体（每个 builder 用 translation/rotation 摆位，
    /// 不被消费——可复用）
    #[pyarg(any, optional)]
    pub(crate) parts: Option<Vec<PyRef<PyColliderBuilder3D>>>,
    /// 体素立方边长（米；"voxels" / "voxelized_mesh" 用）
    #[pyarg(any, optional)]
    pub(crate) voxel_size: Option<ArgIntoFloat>,
    /// 体素格子坐标（扁平 [i,j,k, ...]；"voxels" 用）
    #[pyarg(any, optional)]
    pub(crate) voxels: Option<Vec<i32>>,
    /// 体素化填充模式（"voxelized_mesh" 用）："surface"（只表面体素）/
    /// "flood_fill"（表面 + 内部泛洪——实心体；缺省 flood_fill）
    #[pyarg(any, optional)]
    pub(crate) fill_mode: Option<String>,
    /// 相对刚体原点的偏移（米）
    #[pyarg(any, optional)]
    pub(crate) translation: Option<SfFPoint3>,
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
    /// filter = 可碰撞组位集（bit i = 组 i）
    #[pyarg(any, optional)]
    pub(crate) groups_memberships: Option<u32>,
    #[pyarg(any, optional)]
    pub(crate) groups_filter: Option<u32>,
    /// 冲击力事件（drain_force_events 产出——撞击力度门槛检测）
    #[pyarg(any, optional)]
    pub(crate) force_events: Option<bool>,
    /// 力事件门槛（总力幅值超过才发事件）
    #[pyarg(any, optional)]
    pub(crate) force_threshold: Option<ArgIntoFloat>,
}

/// create_joint(kind, body1=, body2=, ...) 收参
#[derive(FromArgs)]
pub(crate) struct CreateJointArgs {
    /// "spring" 弹簧 / "fixed" 焊接 / "revolute" 转动铰 / "prismatic"
    /// 滑动导轨 / "rope" 绳索（只拉不推）/ "spherical" 球铰
    #[pyarg(any)]
    pub(crate) kind: String,
    #[pyarg(any)]
    pub(crate) body1: u64,
    #[pyarg(any)]
    pub(crate) body2: u64,
    /// 弹簧自然长（米；> 0——上游断言防线；"spring" 必填）
    #[pyarg(any, optional)]
    pub(crate) rest_length: Option<ArgIntoFloat>,
    /// 刚度
    #[pyarg(any, optional)]
    pub(crate) stiffness: Option<ArgIntoFloat>,
    /// 阻尼
    #[pyarg(any, optional)]
    pub(crate) damping: Option<ArgIntoFloat>,
    /// 体 1 局部系锚点（缺省质心）
    #[pyarg(any, optional)]
    pub(crate) anchor1: Option<SfFPoint3>,
    /// 体 2 局部系锚点（缺省质心）
    #[pyarg(any, optional)]
    pub(crate) anchor2: Option<SfFPoint3>,
    /// 两体间碰撞是否保留（缺省 false——弹簧互连体互不碰撞）
    #[pyarg(any, optional)]
    pub(crate) contacts_enabled: Option<bool>,
    /// 绳索最大长（米；"rope" 必填）
    #[pyarg(any, optional)]
    pub(crate) max_distance: Option<ArgIntoFloat>,
    /// 自由轴上的行程限位 (lo, hi)（弧度用于 revolute，米用于
    /// prismatic / rope；缺省不限）
    #[pyarg(any, optional)]
    pub(crate) limits: Option<SfFRange>,
    /// 马达目标速度（revolute 弧度/秒，prismatic 米/秒；给了即开速度马达）
    #[pyarg(any, optional)]
    pub(crate) motor_velocity: Option<ArgIntoFloat>,
    /// 马达最大力（缺省 1000——太小推不动，太大过冲）
    #[pyarg(any, optional)]
    pub(crate) motor_max_force: Option<ArgIntoFloat>,
    /// 马达阻尼系数（缺省 1.0）
    #[pyarg(any, optional)]
    pub(crate) motor_factor: Option<ArgIntoFloat>,
    /// 自由轴方向（revolute / prismatic 用，体 1 局部系；缺省 (1, 0, 0)）
    #[pyarg(any, optional)]
    pub(crate) axis: Option<SfFPoint3>,
}

/// create_multibody_joint(kind, body1=, body2=, ...) 收参
/// （kind = "revolute" / "prismatic" / "spherical" / "fixed"——多体链
/// 关节，IK 的前提）
#[derive(FromArgs)]
pub(crate) struct CreateMultibodyJointArgs3D {
    /// 关节种类："revolute"（单轴转动铰）/ "prismatic"（滑动导轨）/
    /// "spherical"（球铰）/ "fixed"（刚性焊接）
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
    pub(crate) anchor1: Option<SfFPoint3>,
    /// 子体局部系锚点（缺省质心）
    #[pyarg(any, optional)]
    pub(crate) anchor2: Option<SfFPoint3>,
    /// 两体间碰撞是否保留（缺省 false）
    #[pyarg(any, optional)]
    pub(crate) contacts_enabled: Option<bool>,
    /// 自由轴上的行程限位 (lo, hi)（弧度 / 米；缺省不限）
    #[pyarg(any, optional)]
    pub(crate) limits: Option<SfFRange>,
    /// 马达目标速度（给即开速度马达）
    #[pyarg(any, optional)]
    pub(crate) motor_velocity: Option<ArgIntoFloat>,
    /// 马达最大力（缺省 1000）
    #[pyarg(any, optional)]
    pub(crate) motor_max_force: Option<ArgIntoFloat>,
    /// 马达阻尼系数（缺省 1.0）
    #[pyarg(any, optional)]
    pub(crate) motor_factor: Option<ArgIntoFloat>,
    /// 自由轴方向（revolute / prismatic 用；缺省 (1, 0, 0)）
    #[pyarg(any, optional)]
    pub(crate) axis: Option<SfFPoint3>,
}

/// solve_ik(body=, target=, angle=, max_iters=, damping=, offset=,
///          damp_velocity=) 收参
#[derive(FromArgs)]
pub(crate) struct SolveIkArgs3D {
    /// 链上任意一个刚体（通常取末端；按它所在的多体链求解）
    #[pyarg(any)]
    pub(crate) body: u64,
    /// 目标位置（米，世界系）
    #[pyarg(any)]
    pub(crate) target: SfFPoint3,
    /// 目标朝向（欧拉角向量弧度；缺省保持末端当前朝向——只追位置）
    #[pyarg(any, optional)]
    pub(crate) angle: Option<SfFPoint3>,
    /// 迭代上限（缺省 10）
    #[pyarg(any, optional)]
    pub(crate) max_iters: Option<u32>,
    /// 阻尼（缺省 1.0）
    #[pyarg(any, optional)]
    pub(crate) damping: Option<ArgIntoFloat>,
    /// 末端局部点（米，刚体自系；缺省原点）——让这个点落在 target 上
    #[pyarg(any, optional)]
    pub(crate) offset: Option<SfFPoint3>,
    /// 解完把该链的关节速度归零（缺省 true）——不归零则重力速度逐帧
    /// 累积，整条臂会持续下垂
    #[pyarg(any, optional)]
    pub(crate) damp_velocity: Option<bool>,
}

/// SoftBodyBuilder3D(kind="cuboid"|"cloth"|"sphere"|"rope"|"polygon"|
///                   "trimesh"|"polyline", 形状参数…, 材质参数…)
#[derive(FromArgs)]
pub(crate) struct SoftBodyBuilderArgs3D {
    /// 软体形状（rapier 原生便捷构造器）
    #[pyarg(any)]
    pub(crate) kind: String,
    /// cuboid / sphere 中心（米；缺省原点）
    #[pyarg(any, optional)]
    pub(crate) center: Option<SfFPoint3>,
    /// sphere 半径（米）
    #[pyarg(any, optional)]
    pub(crate) radius: Option<ArgIntoFloat>,
    /// sphere 细分级别 / rope 粒子数（缺省 2 / 10）
    #[pyarg(any, optional)]
    pub(crate) particles: Option<u32>,
    /// cuboid 半尺寸 (hx, hy, hz)（米）
    #[pyarg(any, optional)]
    pub(crate) half_extents: Option<SfFPoint3>,
    /// cuboid 三轴格数（缺省 3 / 3 / 3）
    #[pyarg(any, optional)]
    pub(crate) nx: Option<u32>,
    #[pyarg(any, optional)]
    pub(crate) ny: Option<u32>,
    #[pyarg(any, optional)]
    pub(crate) nz: Option<u32>,
    /// cloth 原点（一角，米）
    #[pyarg(any, optional)]
    pub(crate) origin: Option<SfFPoint3>,
    /// cloth 两条边向量（du / dv，米）
    #[pyarg(any, optional)]
    pub(crate) du: Option<SfFPoint3>,
    #[pyarg(any, optional)]
    pub(crate) dv: Option<SfFPoint3>,
    /// cloth 两方向格数（缺省 8 / 8）
    #[pyarg(any, optional)]
    pub(crate) nu: Option<u32>,
    #[pyarg(any, optional)]
    pub(crate) nv: Option<u32>,
    /// rope 起点 / 终点（米）
    #[pyarg(any, optional)]
    pub(crate) start: Option<SfFPoint3>,
    #[pyarg(any, optional)]
    pub(crate) end: Option<SfFPoint3>,
    /// polygon 顶点列（[(x, y, z), ...]）
    #[pyarg(any, optional)]
    pub(crate) points: Option<Vec<SfFPoint3>>,
    /// trimesh / polyline 顶点（扁平 xyz）
    #[pyarg(any, optional)]
    pub(crate) vertices: Option<Vec<PyObjectRef>>,
    /// trimesh 三角索引 / polyline 边索引（扁平）
    #[pyarg(any, optional)]
    pub(crate) indices: Option<Vec<u32>>,
    /// 钉住不动的粒子下标（悬挂点）
    #[pyarg(any, optional)]
    pub(crate) pinned_particles: Option<Vec<u32>>,
    /// 全族约束自然频率（Hz；缺省 20——越大越硬）
    #[pyarg(any, optional)]
    pub(crate) edge_frequency: Option<ArgIntoFloat>,
    /// 全族阻尼比（缺省 1.0）
    #[pyarg(any, optional)]
    pub(crate) edge_damping: Option<ArgIntoFloat>,
    /// 体积保持（闭合体内部压力约束）
    #[pyarg(any, optional)]
    pub(crate) volume_preservation: Option<bool>,
    /// 目标体积倍率（> 1 充气膨胀）
    #[pyarg(any, optional)]
    pub(crate) volume_factor: Option<ArgIntoFloat>,
    /// 形状匹配（把粒子拉向最佳刚体位姿——果冻感）
    #[pyarg(any, optional)]
    pub(crate) shape_matching: Option<bool>,
    /// 自碰撞
    #[pyarg(any, optional)]
    pub(crate) self_contacts: Option<bool>,
    /// 每粒子质量（千克；缺省 1）
    #[pyarg(any, optional)]
    pub(crate) mass: Option<ArgIntoFloat>,
    /// 粒子半径（米；软体的碰撞厚度）
    #[pyarg(any, optional)]
    pub(crate) particle_radius: Option<ArgIntoFloat>,
    /// 线性阻尼
    #[pyarg(any, optional)]
    pub(crate) linear_damping: Option<ArgIntoFloat>,
    /// 重力缩放（0 = 悬浮）
    #[pyarg(any, optional)]
    pub(crate) gravity_scale: Option<ArgIntoFloat>,
    /// 撕裂应变（超出即断，缺省不断）
    #[pyarg(any, optional)]
    pub(crate) tear_strain: Option<ArgIntoFloat>,
}

/// CharacterController3D(offset=0.02, up=(0, 1, 0), …) 收参
#[derive(FromArgs)]
pub(crate) struct CharacterControllerArgs3D {
    /// 皮肤厚度（米；缺省 0.02）
    #[pyarg(any, optional)]
    pub(crate) offset: Option<ArgIntoFloat>,
    /// 上方向（缺省 (0, 1, 0)）
    #[pyarg(any, optional)]
    pub(crate) up: Option<SfFPoint3>,
    /// 可攀爬的最大坡度（弧度；缺省 45°）
    #[pyarg(any, optional)]
    pub(crate) max_slope_climb_angle: Option<ArgIntoFloat>,
    /// 开始下滑的最小坡度（弧度；缺省 30°）
    #[pyarg(any, optional)]
    pub(crate) min_slope_slide_angle: Option<ArgIntoFloat>,
    /// 贴墙滑动（缺省 true）
    #[pyarg(any, optional)]
    pub(crate) slide: Option<bool>,
    /// 贴地吸附距离（米；缺省关闭）
    #[pyarg(any, optional)]
    pub(crate) snap_to_ground: Option<ArgIntoFloat>,
    /// 自动上台阶 (max_height, min_width)（米；缺省关闭）
    #[pyarg(any, optional)]
    pub(crate) autostep: Option<SfFRange>,
}

impl Constructor for PyColliderBuilder3D {
    type Args = ColliderBuilderArgs;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        vm: &VirtualMachine,
    ) -> PyResult<Self> {
        let mut c = match args.kind.as_str() {
            "cuboid" => {
                let (Some(hx), Some(hy), Some(hz)) = (args.hx, args.hy, args.hz) else {
                    return Err(vm.new_value_error("cuboid 须给 hx / hy / hz（半尺寸，米）"));
                };
                SfColliderBuilder::cuboid(
                    hx.into_float() as f32,
                    hy.into_float() as f32,
                    hz.into_float() as f32,
                )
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
            "cylinder" => {
                let (Some(hh), Some(r)) = (args.half_height, args.radius) else {
                    return Err(vm.new_value_error("cylinder 须给 half_height / radius（米）"));
                };
                SfColliderBuilder::cylinder(hh.into_float() as f32, r.into_float() as f32)
            }
            "cone" => {
                let (Some(hh), Some(r)) = (args.half_height, args.radius) else {
                    return Err(vm.new_value_error("cone 须给 half_height / radius（米）"));
                };
                SfColliderBuilder::cone(hh.into_float() as f32, r.into_float() as f32)
            }
            "trimesh" => {
                let (Some(verts), Some(idx)) = (args.vertices.as_ref(), args.indices.as_ref())
                else {
                    return Err(vm.new_value_error("trimesh 须给 vertices / indices"));
                };
                if verts.len() % 3 != 0 {
                    return Err(vm.new_value_error("vertices 长度须为 3 的倍数（扁平 xyz）"));
                }
                if idx.len() % 3 != 0 {
                    return Err(vm.new_value_error("indices 长度须为 3 的倍数（三角索引）"));
                }
                let points = flat_vertices_3d(verts, vm)?;
                let tris: Vec<_> = idx.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
                SfColliderBuilder::trimesh(points, tris).map_err(|e| {
                    vm.new_value_error(format!("trimesh 构建失败: {e:?}"))
                })?
            }
            "capsule_x" | "capsule_z" => {
                let (Some(hh), Some(r)) = (args.half_height, args.radius) else {
                    return Err(vm.new_value_error("capsule_x / capsule_z 须给 half_height / radius"));
                };
                let (hh, r) = (hh.into_float() as f32, r.into_float() as f32);
                if args.kind == "capsule_x" {
                    SfColliderBuilder::capsule_x(hh, r)
                } else {
                    SfColliderBuilder::capsule_z(hh, r)
                }
            }
            "segment" => {
                let Some(verts) = args.vertices.as_ref() else {
                    return Err(vm.new_value_error("segment 须给 vertices（两端点扁平 6 个数）"));
                };
                let vs = flat_vertices_3d(verts, vm)?;
                if vs.len() != 2 {
                    return Err(vm.new_value_error("segment 的 vertices 须恰好 2 个点（6 个数）"));
                }
                SfColliderBuilder::segment(vs[0], vs[1])
            }
            "triangle" => {
                let Some(verts) = args.vertices.as_ref() else {
                    return Err(vm.new_value_error("triangle 须给 vertices（三顶点扁平 9 个数）"));
                };
                let vs = flat_vertices_3d(verts, vm)?;
                if vs.len() != 3 {
                    return Err(vm.new_value_error("triangle 的 vertices 须恰好 3 个点（9 个数）"));
                }
                if let Some(br) = args.border_radius {
                    SfColliderBuilder::round_triangle(vs[0], vs[1], vs[2], br.into_float() as f32)
                } else {
                    SfColliderBuilder::triangle(vs[0], vs[1], vs[2])
                }
            }
            "polyline" => {
                let Some(verts) = args.vertices.as_ref() else {
                    return Err(vm.new_value_error("polyline 须给 vertices（扁平 xyz）"));
                };
                let vs = flat_vertices_3d(verts, vm)?;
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
            "convex_hull" => {
                let Some(verts) = args.vertices.as_ref() else {
                    return Err(vm.new_value_error("convex_hull 须给 vertices（任意点集）"));
                };
                let vs = flat_vertices_3d(verts, vm)?;
                let built = match args.border_radius {
                    Some(br) => {
                        SfColliderBuilder::round_convex_hull(&vs, br.into_float() as f32)
                    }
                    None => SfColliderBuilder::convex_hull(&vs),
                };
                built.ok_or_else(|| vm.new_value_error("convex_hull 退化（点数不足或共面）"))?
            }
            "convex_mesh" => {
                let (Some(verts), Some(ix)) = (args.vertices.as_ref(), args.indices.as_ref())
                else {
                    return Err(vm.new_value_error("convex_mesh 须给 vertices / indices"));
                };
                let vs = flat_vertices_3d(verts, vm)?;
                let tris = flat_tris_3d(ix, vm)?;
                let built = match args.border_radius {
                    Some(br) => SfColliderBuilder::round_convex_mesh(
                        vs,
                        &tris,
                        br.into_float() as f32,
                    ),
                    None => SfColliderBuilder::convex_mesh(vs, &tris),
                };
                built.ok_or_else(|| vm.new_value_error("convex_mesh 构建失败（网格非凸或索引非法）"))?
            }
            "round_cuboid" => {
                let (Some(hx), Some(hy), Some(hz)) = (args.hx, args.hy, args.hz) else {
                    return Err(vm.new_value_error("round_cuboid 须给 hx / hy / hz"));
                };
                SfColliderBuilder::round_cuboid(
                    hx.into_float() as f32,
                    hy.into_float() as f32,
                    hz.into_float() as f32,
                    args.border_radius.map(|v| v.into_float() as f32).unwrap_or(0.0),
                )
            }
            "round_cylinder" | "round_cone" => {
                let (Some(hh), Some(r)) = (args.half_height, args.radius) else {
                    return Err(vm.new_value_error("round_cylinder / round_cone 须给 half_height / radius"));
                };
                let br = args.border_radius.map(|v| v.into_float() as f32).unwrap_or(0.0);
                let (hh, r) = (hh.into_float() as f32, r.into_float() as f32);
                if args.kind == "round_cylinder" {
                    SfColliderBuilder::round_cylinder(hh, r, br)
                } else {
                    SfColliderBuilder::round_cone(hh, r, br)
                }
            }
            "heightfield" => {
                let (Some(hs), Some(sc)) = (args.heights.as_ref(), args.scale) else {
                    return Err(vm.new_value_error(
                        "heightfield 须给 heights / scale（单元格尺寸，米）",
                    ));
                };
                let n = (hs.len() as f64).sqrt().round() as usize;
                if n < 2 || n * n != hs.len() {
                    return Err(vm.new_value_error(format!(
                        "heightfield 高度个数须为 n×n（n ≥ 2），实际 {}",
                        hs.len()
                    )));
                }
                let grid = SfArray2::new(
                    n,
                    n,
                    flat_floats(hs, vm)?,
                );
                SfColliderBuilder::heightfield(grid, SfVector3::new(sc.0, sc.1, sc.2))
            }
            "compound" => {
                let Some(parts) = args.parts.as_ref() else {
                    return Err(vm.new_value_error("compound 须给 parts=[ColliderBuilder3D, ...]"));
                };
                if parts.is_empty() {
                    return Err(vm.new_value_error("compound 的 parts 不能为空"));
                }
                let mut shapes = Vec::with_capacity(parts.len());
                for p in parts {
                    // 每个子 builder 一次性取出（用后失效，防两份状态）
                    let b = p.builder.borrow_mut().take().ok_or_else(|| {
                        vm.new_value_error("compound 的某个子 ColliderBuilder3D 已被消费")
                    })?;
                    let c = b.build();
                    shapes.push((*c.position(), c.shared_shape().clone()));
                }
                SfColliderBuilder::compound(shapes)
            }
            "voxels" => {
                let (Some(vs), Some(vox)) = (args.voxel_size, args.voxels.clone()) else {
                    return Err(
                        vm.new_value_error("voxels 须给 voxel_size（立方边长，米）/ voxels（扁平格子坐标）")
                    );
                };
                if vox.is_empty() || vox.len() % 3 != 0 {
                    return Err(vm.new_value_error("voxels 长度须为 3 的倍数（扁平 i,j,k）"));
                }
                let s = vs.into_float() as f32;
                let cells: Vec<_> = vox
                    .chunks_exact(3)
                    .map(|c| SfIVector3::new(c[0], c[1], c[2]))
                    .collect();
                SfColliderBuilder::voxels([s, s, s].into(), &cells)
            }
            "voxelized_mesh" => {
                let (Some(verts), Some(idx)) = (args.vertices.as_ref(), args.indices.as_ref())
                else {
                    return Err(vm.new_value_error("voxelized_mesh 须给 vertices / indices"));
                };
                let Some(vs) = args.voxel_size else {
                    return Err(vm.new_value_error("voxelized_mesh 须给 voxel_size（体素边长，米）"));
                };
                if verts.len() % 3 != 0 || idx.len() % 3 != 0 || idx.is_empty() {
                    return Err(vm.new_value_error(
                        "vertices 须为 3 的倍数（扁平 xyz）/ indices 须为 3 的倍数且非空",
                    ));
                }
                let points = flat_vertices_3d(verts, vm)?;
                let tris: Vec<_> = idx.chunks_exact(3).map(|t| [t[0], t[1], t[2]]).collect();
                let fill = match args.fill_mode.as_deref().unwrap_or("flood_fill") {
                    "surface" => SfFillMode3::SurfaceOnly,
                    "flood_fill" | "flood_fill_cavities" => SfFillMode3::FloodFill {
                        detect_cavities: args.fill_mode.as_deref() == Some("flood_fill_cavities"),
                    },
                    other => {
                        return Err(vm.new_value_error(format!(
                            "fill_mode 须为 'surface' / 'flood_fill' / 'flood_fill_cavities'，实际 {other:?}"
                        )))
                    }
                };
                SfColliderBuilder::voxelized_mesh(&points, &tris, vs.into_float() as f32, fill)
            }
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'cuboid' / 'ball' / 'capsule' / 'capsule_x' / 'capsule_z' / \
                     'cylinder' / 'cone' / 'segment' / 'triangle' / 'trimesh' / 'polyline' / \
                     'convex_hull' / 'convex_mesh' / 'round_cuboid' / 'round_cylinder' / \
                     'round_cone' / 'heightfield' / 'compound' / 'voxels' / 'voxelized_mesh'，\
                     实际 {other:?}"
                )))
            }
        };
        if let Some(t) = args.translation {
            c = c.translation([t.0, t.1, t.2].into());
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
        if let (Some(m), Some(f)) = (args.groups_memberships, args.groups_filter) {
            c = c.collision_groups(InteractionGroups::new(
                SfGroup::from_bits_truncate(m),
                SfGroup::from_bits_truncate(f),
                InteractionTestMode::And,
            ));
        }
        let mut ev = SfActiveEvents3::default();
        if args.events.unwrap_or(false) {
            ev |= SfActiveEvents3::COLLISION_EVENTS;
        }
        if args.force_events.unwrap_or(false) {
            ev |= SfActiveEvents3::CONTACT_FORCE_EVENTS;
            if let Some(t) = args.force_threshold {
                c = c.contact_force_event_threshold(t.into_float() as f32);
            }
        }
        if ev != SfActiveEvents3::default() {
            c = c.active_events(ev);
        }
        Ok(Self {
            builder: RefCell::new(Some(c)),
        })
    }
}

/// DebugDraw(collider_shapes=True, contacts=True, joints=False,
///           aabbs=False, axes=False, soft_bodies=False, soft_stress=False,
///           solver_contacts=False, pseudo_normals=False,
///           soft_volume_contacts=False)——渲染内容位集（rapier 原生语义）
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
    /// 软体元素线框（DebugRenderMode::SOFT_BODIES）
    #[pyarg(any, optional)]
    pub(crate) soft_bodies: Option<bool>,
    /// 软体按载荷着色（SOFT_BODY_STRESS，配 soft_bodies 用）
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

fn mode_from_args(args: &DebugDrawArgs, base: DebugRenderMode) -> DebugRenderMode {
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

impl Constructor for PySoftBodyBuilder3D {
    type Args = SoftBodyBuilderArgs3D;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        vm: &VirtualMachine,
    ) -> PyResult<Self> {
        let center = args.center.map(|c| [c.0, c.1, c.2].into()).unwrap_or_default();
        let mut b = match args.kind.as_str() {
            "cuboid" => {
                let Some(he) = args.half_extents else {
                    return Err(vm.new_value_error("cuboid 须给 half_extents（半尺寸，米）"));
                };
                SfSoftBodyBuilder3::cuboid(
                    center,
                    [he.0, he.1, he.2].into(),
                    args.nx.unwrap_or(3) as usize,
                    args.ny.unwrap_or(3) as usize,
                    args.nz.unwrap_or(3) as usize,
                )
            }
            "cloth" => {
                let (Some(o), Some(du), Some(dv)) = (args.origin, args.du, args.dv) else {
                    return Err(vm.new_value_error("cloth 须给 origin / du / dv（米）"));
                };
                SfSoftBodyBuilder3::cloth(
                    [o.0, o.1, o.2].into(),
                    [du.0, du.1, du.2].into(),
                    [dv.0, dv.1, dv.2].into(),
                    args.nu.unwrap_or(8) as usize,
                    args.nv.unwrap_or(8) as usize,
                )
            }
            "sphere" => {
                let Some(r) = args.radius else {
                    return Err(vm.new_value_error("sphere 须给 radius（半径，米）"));
                };
                SfSoftBodyBuilder3::sphere(
                    center,
                    r.into_float() as f32,
                    args.particles.unwrap_or(2) as usize,
                )
            }
            "rope" => {
                let (Some(s), Some(e)) = (args.start, args.end) else {
                    return Err(vm.new_value_error("rope 须给 start / end（端点，米）"));
                };
                SfSoftBodyBuilder3::rope(
                    [s.0, s.1, s.2].into(),
                    [e.0, e.1, e.2].into(),
                    args.particles.unwrap_or(10) as usize,
                )
            }
            "polygon" | "polyline" => {
                // 3D 没有 polygon/polyline 便捷构造器：给一堆点 + 边表就等价
                let Some(verts) = args.vertices.as_ref() else {
                    return Err(vm.new_value_error(
                        "polygon / polyline 在 3D 须给 vertices（扁平 xyz）+ 可选 indices（边表）",
                    ));
                };
                let vs = flat_vertices_3d(verts, vm)?;
                let mut b = SfSoftBodyBuilder3::new(vs);
                if let Some(ix) = args.indices.as_ref() {
                    if ix.len() % 2 != 0 {
                        return Err(vm.new_value_error("indices 长度须为 2 的倍数（边表）"));
                    }
                    b = b.edges(ix.chunks_exact(2).map(|c| [c[0], c[1]]).collect());
                }
                b
            }
            "volumetric" => {
                let (Some(verts), Some(ix)) = (args.vertices.as_ref(), args.indices.as_ref())
                else {
                    return Err(vm.new_value_error(
                        "volumetric 须给 vertices / indices（闭合外向网格）+ particles（单元边长）",
                    ));
                };
                let vs = flat_vertices_3d(verts, vm)?;
                let tris = flat_tris_3d(ix, vm)?;
                let cell = args
                    .particles
                    .map(|p| p as f32)
                    .unwrap_or(0.2);
                SfSoftBodyBuilder3::volumetric(&vs, &tris, cell)
                    .ok_or_else(|| vm.new_value_error("volumetric 失败（网格不闭合或包不出体积）"))?
            }
            "trimesh" => {
                let (Some(verts), Some(ix)) = (args.vertices.as_ref(), args.indices.as_ref())
                else {
                    return Err(vm.new_value_error("trimesh 须给 vertices / indices"));
                };
                let vs = flat_vertices_3d(verts, vm)?;
                let tris = flat_tris_3d(ix, vm)?;
                SfSoftBodyBuilder3::trimesh(vs, tris)
                    .ok_or_else(|| vm.new_value_error("trimesh 构建失败（索引非法）"))?
            }
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'cuboid' / 'cloth' / 'sphere' / 'rope' / 'polygon' / \
                     'volumetric' / 'trimesh'，实际 {other:?}"
                )))
            }
        };
        if let Some(pins) = args.pinned_particles.as_ref() {
            b = b.pinned_particles(pins.iter().copied());
        }
        if args.edge_frequency.is_some() || args.edge_damping.is_some() {
            b = b.softness(SfSpringCoeff3::new(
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

impl Constructor for PyCharacterController3D {
    type Args = CharacterControllerArgs3D;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        _vm: &VirtualMachine,
    ) -> PyResult<Self> {
        let mut c = SfCharacter3::default();
        if let Some(o) = args.offset {
            c.offset = SfCharLen3::Absolute(o.into_float() as f32);
        }
        if let Some(u) = args.up {
            c.up = [u.0, u.1, u.2].into();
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
            c.snap_to_ground = Some(SfCharLen3::Absolute(d.into_float() as f32));
        }
        if let Some(r) = args.autostep {
            c.autostep = Some(SfAutostep3 {
                max_height: SfCharLen3::Absolute(r.0),
                min_width: SfCharLen3::Absolute(r.1),
                include_dynamic_bodies: true,
            });
        }
        Ok(Self {
            inner: RefCell::new(c),
        })
    }
}

#[pyclass(with(Constructor))]
impl PyCharacterController3D {
    /// move_and_slide(world, collider_handle, (dx, dy, dz), dt=None)
    /// -> (applied_dx, applied_dy, applied_dz, grounded)：用角色碰撞体的
    /// 形状做扫掠解算，返回**实际能走多远**（撞墙截断、上坡贴地、下坡
    /// 吸附）。调用方拿到位移自己写回：
    /// `set_next_kinematic_translation(pos + applied)`。
    #[pymethod]
    fn move_and_slide(
        &self,
        world: PyRef<PyPhysicsWorld3D>,
        collider_handle: u64,
        desired: SfFPoint3,
        dt: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<(f32, f32, f32, bool)> {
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
            SfVector3::new(desired.0, desired.1, desired.2),
            |_| {},
        );
        Ok((
            movement.translation.x,
            movement.translation.y,
            movement.translation.z,
            movement.grounded,
        ))
    }

    /// set_up((x, y, z))：改上方向
    #[pymethod]
    fn set_up(&self, up: SfFPoint3) {
        self.inner.borrow_mut().up = [up.0, up.1, up.2].into();
    }
}

impl Constructor for PyDebugDraw3D {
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

/// DebugLinesRenderer(eye=(0, 6, 14), target=(0, 0, 0), fov=1.0)——调试线
/// 绘制器（3D：look-at 透视相机；GPU 惰性装配——首次 draw_debug_3d 时
/// 须已 set_mode；fov = 垂直视场角**弧度**）
#[derive(FromArgs)]
pub(crate) struct DebugLinesRendererArgs {
    #[pyarg(any, optional)]
    pub(crate) eye: Option<SfFPoint3>,
    #[pyarg(any, optional)]
    pub(crate) target: Option<SfFPoint3>,
    /// 垂直视场角（**弧度**；1.0 ≈ 57°）
    #[pyarg(any, optional)]
    pub(crate) fov: Option<ArgIntoFloat>,
}

impl Constructor for PyDebugLinesRenderer3D {
    type Args = DebugLinesRendererArgs;

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        _vm: &VirtualMachine,
    ) -> PyResult<Self> {
        let eye = args
            .eye
            .unwrap_or(SfFPoint3(0.0, 6.0, 14.0));
        let target = args.target.unwrap_or(SfFPoint3(0.0, 0.0, 0.0));
        // 构造带 lookat 参数（eye/target/fov 任一）= **显式相机意图**
        // （与 set_camera_lookat py 口同语义）——follow 自动解除，构造
        // 相机生效（v3.1 默认跟随 Screen.camera 不得覆盖显式 lookat
        // ——米制世界 × 像素正交 = 内容缩成中心极小一团，rapier3d_test
        // 实测 2026-11-19）；无参构造 = 无显式相机，跟随 Screen.camera
        let explicit_lookat =
            args.eye.is_some() || args.target.is_some() || args.fov.is_some();
        Ok(Self {
            camera: RefCell::new(Camera3 {
                eye: [eye.0, eye.1, eye.2],
                target: [target.0, target.1, target.2],
                fov_y: args.fov.map(|f| f.into_float() as f32).unwrap_or(1.0),
            }),
            camera_epoch: Cell::new(1),
            explicit_mvp: RefCell::new(None),
            follow_global: Cell::new(!explicit_lookat),
            states: RefCell::new(Vec::new()),
        })
    }
}

// ── 相机参数 + 渲染器惰性装配状态（GPU 句柄在首次 draw 时取）──

/// look-at 相机参数（Python 侧可改；draw 时按 epoch/视口脏置应用）
pub(crate) struct Camera3 {
    pub(crate) eye: [f32; 3],
    pub(crate) target: [f32; 3],
    pub(crate) fov_y: f32,
}

pub(crate) struct RendererGpu3D {
    pub(crate) renderer: SfDebugLinesRenderer,
    pub(crate) access: Arc<starfish_render::render_resource_access::RenderResourceAccess>,
    pub(crate) viewport: (u32, u32),
    pub(crate) camera_epoch: u32,
}

// ── pymethod 实现（#[pyclass] impl 块——每类型 crate 内唯一）──────

// builder 无实例方法面——仅声明构造协议归属（RP 空属性 impl 块）

#[pyclass(with(Constructor))]
impl PyRigidBodyBuilder3D {}


#[pyclass(with(Constructor))]
impl PyColliderBuilder3D {}

#[pyclass(with(Constructor))]
impl PySoftBodyBuilder3D {}


#[pyclass(with(Constructor))]
impl PyPhysicsWorld3D {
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
        body: PyRef<PyRigidBodyBuilder3D>,
        collider: PyRef<PyColliderBuilder3D>,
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

    /// translation(body_handle) -> (x, y, z)（米，世界系）
    #[pymethod]
    fn translation(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<(f32, f32, f32)> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        let t = body.translation();
        Ok((t.x, t.y, t.z))
    }

    /// rotation(body_handle) -> (x, y, z, w)：姿态四元数（Python 惯例
    /// xyzw 序；nalgebra 内部标量在前的换序在此收口）
    #[pymethod]
    fn rotation(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<(f32, f32, f32, f32)> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        let q = body.rotation();
        Ok((q.x, q.y, q.z, q.w))
    }

    /// linvel(body_handle) -> (vx, vy, vz)（米/秒）
    #[pymethod]
    fn linvel(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<(f32, f32, f32)> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        let v = body.linvel();
        Ok((v.x, v.y, v.z))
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

    // ── 写入面（3D v2：游戏操控 / 触发器 / 查询——与 2D 同款语义）──

    /// set_translation(body_handle, (x, y, z))：瞬移（自动唤醒）
    #[pymethod]
    fn set_translation(
        &self,
        body_handle: u64,
        pos: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_translation([pos.0, pos.1, pos.2].into(), true);
        Ok(())
    }

    /// set_rotation(body_handle, (rx, ry, rz))：设姿态（欧拉角向量弧度；
    /// 自动唤醒——与构造 kwargs 同语义）
    #[pymethod]
    fn set_rotation(
        &self,
        body_handle: u64,
        r: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_rotation(
            rapier_starfish_debug::dim3::prelude::rotation_from_angle([r.0, r.1, r.2].into()),
            true,
        );
        Ok(())
    }

    /// set_linvel(body_handle, (vx, vy, vz))：设线速度（自动唤醒）
    #[pymethod]
    fn set_linvel(&self, body_handle: u64, v: SfFPoint3, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_linvel([v.0, v.1, v.2].into(), true);
        Ok(())
    }

    /// set_angvel(body_handle, (wx, wy, wz))：设角速度（自动唤醒）
    #[pymethod]
    fn set_angvel(&self, body_handle: u64, w: SfFPoint3, vm: &VirtualMachine) -> PyResult<()> {
        let mut world = self.inner.borrow_mut();
        let body = world
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_angvel([w.0, w.1, w.2].into(), true);
        Ok(())
    }

    /// apply_impulse(body_handle, (ix, iy, iz))：施加冲量（自动唤醒）
    #[pymethod]
    fn apply_impulse(
        &self,
        body_handle: u64,
        impulse: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.apply_impulse([impulse.0, impulse.1, impulse.2].into(), true);
        Ok(())
    }

    /// wake_up(body_handle)：唤醒休眠体
    #[pymethod]
    fn wake_up(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get().wake_up(unpack_body(body_handle), false);
        Ok(())
    }

    /// set_gravity((gx, gy, gz))：改重力（下一帧生效）
    #[pymethod]
    fn set_gravity(&self, g: SfFPoint3) {
        self.inner.borrow_mut().get().gravity = [g.0, g.1, g.2].into();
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

    /// create_joint(kind="spring", body1=, body2=, rest_length=,
    ///               stiffness=, damping=, anchor1=, anchor2=,
    ///               contacts_enabled=False, limits=, motor_velocity=,
    ///               motor_max_force=, motor_factor=, axis=) -> int
    /// ——脉冲关节创建（返回关节句柄——remove_joint 消费）。
    /// - "spring"：弹簧（rest_length 自然长 / stiffness / damping）
    /// - "fixed"：刚性焊接（两体成一体）
    /// - "revolute"：转动铰（`axis` 缺省 (1,0,0)，限位弧度）
    /// - "prismatic"：滑动导轨（`axis` 缺省 (1,0,0)，限位米）
    /// - "rope"：绳索（`max_distance` 必填；只拉不推，长度上限）
    /// - "spherical"：球铰（三轴自由转，万向节/肩关节）
    /// 锚点缺省各自质心；限位/马达挂在关节自由轴上。
    /// ⚠️ panic 面：rest_length ≤ 0 上游断言——须 > 0。
    #[pymethod]
    fn create_joint(&self, args: CreateJointArgs, vm: &VirtualMachine) -> PyResult<u64> {
        let mut w = self.inner.borrow_mut();
        let b1 = unpack_body(args.body1);
        let b2 = unpack_body(args.body2);
        let axis = args.axis.unwrap_or(SfFPoint3(1.0, 0.0, 0.0));
        let axis: SfVector3 = [axis.0, axis.1, axis.2].into();
        // 各 kind 先造 builder，再统一转 GenericJoint 挂限位/马达
        let mut generic: SfGenericJoint;
        let main_axis: SfJointAxis3;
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
                let mut j = SfSpringJointBuilder3::new(rest, k, d);
                if let Some(a) = args.anchor1 {
                    j = j.local_anchor1([a.0, a.1, a.2].into());
                }
                if let Some(a) = args.anchor2 {
                    j = j.local_anchor2([a.0, a.1, a.2].into());
                }
                if args.contacts_enabled.unwrap_or(false) {
                    j = j.contacts_enabled(true);
                }
                return Ok(pack_joint(w.get().insert_impulse_joint(b1, b2, j)));
            }
            "fixed" => {
                generic = SfFixedJointBuilder3::new().into();
                main_axis = SfJointAxis3::AngX;
            }
            "revolute" => {
                generic = SfRevoluteJointBuilder3::new(axis).into();
                main_axis = SfJointAxis3::AngX;
            }
            "spherical" => {
                generic = SfSphericalJointBuilder3::new().into();
                // 球铰三轴自由：限位/马达只对 X 轴有意义，缺省不用
                main_axis = SfJointAxis3::AngX;
            }
            "prismatic" => {
                generic = SfPrismaticJointBuilder3::new(axis).into();
                main_axis = SfJointAxis3::LinX;
            }
            "rope" => {
                let Some(max) = args.max_distance else {
                    return Err(vm.new_value_error("rope 须给 max_distance（最大长度，米）"));
                };
                generic = SfRopeJointBuilder3::new(max.into_float() as f32).into();
                main_axis = SfJointAxis3::LinX;
            }
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'spring' / 'fixed' / 'revolute' / 'spherical' / 'prismatic' / \
                     'rope'，实际 {other:?}"
                )))
            }
        }
        // 锚点 / 接触开关统一在 GenericJoint 上设（各 builder 的链式位等价）
        if let Some(a) = args.anchor1 {
            generic.set_local_anchor1([a.0, a.1, a.2].into());
        }
        if let Some(a) = args.anchor2 {
            generic.set_local_anchor2([a.0, a.1, a.2].into());
        }
        generic.set_contacts_enabled(args.contacts_enabled.unwrap_or(false));
        if let Some(l) = args.limits {
            generic.set_limits(main_axis, [l.0, l.1]);
        }
        if let Some(v) = args.motor_velocity {
            generic.set_motor_model(main_axis, SfMotorModel3::ForceBased);
            generic.set_motor_velocity(
                main_axis,
                v.into_float() as f32,
                args.motor_factor.map(|f| f.into_float() as f32).unwrap_or(1.0),
            );
            generic.set_motor_max_force(
                main_axis,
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

    /// joint_bodies(handle) -> (body1, body2)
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

    /// joint_limits(handle, axis) -> (lo, hi) | None（axis = "lin_x"/"lin_y"/
    /// "lin_z"/"ang_x"/"ang_y"/"ang_z"）
    #[pymethod]
    fn joint_limits(
        &self,
        handle: u64,
        axis: String,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(f32, f32)>> {
        let a = joint_axis_3d(&axis, vm)?;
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
        let a = joint_axis_3d(&axis, vm)?;
        let mut w = self.inner.borrow_mut();
        let j = w
            .get()
            .impulse_joints
            .get_mut(unpack_joint(handle), true)
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?;
        j.data.set_limits(a, [lo.into_float() as f32, hi.into_float() as f32]);
        Ok(())
    }

    /// joint_motor(handle, axis) -> (target_vel, target_pos, max_force) | None
    #[pymethod]
    fn joint_motor(
        &self,
        handle: u64,
        axis: String,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(f32, f32, f32)>> {
        let a = joint_axis_3d(&axis, vm)?;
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
    /// max_force=None)：**运行时改马达**（速度模式给 target_vel；位置伺服
    /// 给 target_pos）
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
        let a = joint_axis_3d(&axis, vm)?;
        let mut w = self.inner.borrow_mut();
        let j = w
            .get()
            .impulse_joints
            .get_mut(unpack_joint(handle), true)
            .ok_or_else(|| vm.new_value_error("关节句柄无效"))?;
        if j.data.motor_model(a).is_none() {
            j.data
                .set_motor_model(a, rapier_starfish_debug::dim3::prelude::MotorModel::ForceBased);
        }
        if let Some(v) = target_vel.flatten() {
            j.data.set_motor_velocity(a, v.into_float() as f32, 1.0);
        }
        if let Some(p) = target_pos.flatten() {
            j.data.set_motor_position(a, p.into_float() as f32, 1.0e4, 1.0e2);
        }
        if let Some(f) = max_force.flatten() {
            j.data.set_motor_max_force(a, f.into_float() as f32);
        }
        Ok(())
    }

    /// set_joint_motor_model(handle, axis, model)："force" / "acceleration"
    #[pymethod]
    fn set_joint_motor_model(
        &self,
        handle: u64,
        axis: String,
        model: String,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        use rapier_starfish_debug::dim3::prelude::MotorModel as M;
        let a = joint_axis_3d(&axis, vm)?;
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

    /// set_joint_enabled(handle, enabled)：临时禁用/启用关节（不断开）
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

    /// num_joints() / num_multibody_joints()：脉冲关节 / 多体关节数量
    #[pymethod]
    fn num_joints(&self) -> usize {
        self.inner.borrow().get_ref().impulse_joints.len()
    }

    /// num_multibody_joints() -> int
    #[pymethod]
    fn num_multibody_joints(&self) -> usize {
        self.inner.borrow().get_ref().multibody_joints.iter().count()
    }

    /// drain_events() -> [(kind, collider_handle1, collider_handle2), ...]：
    /// 排空自上帧以来的碰撞事件（kind = "started" | "stopped"；仅
    /// `ColliderBuilder3D(events=True)` 的碰撞体产生事件——传感器触发器
    /// 同此通道）。每帧调用一次，不清也不丢（通道缓冲按步累积）。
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
    /// 设门槛——撞击伤害判定/击碎反馈的判定源）。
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
    /// 分组（换阵营/临时免伤的运行时开关）。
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
        match self
            .inner
            .borrow_mut()
            .get()
            .colliders
            .get_mut(unpack_collider(handle))
        {
            Some(co) => {
                co.set_collision_groups(g);
                Ok(())
            }
            None => Err(vm.new_value_error("collider 句柄无效")),
        }
    }

    /// 射线查询（dir 非单位向量按其模长定射线长；max_toi 为 dir 模长的
    /// 倍数上限，None = 缺省 100.0——RP 方法参数无缺省，Python 侧显式传
    /// None）。⚠️ 时序契约：insert 后**须至少 step 一次**方可查询
    /// （broad_phase 时序——实测 insert 后立即查询返回 None）。
    #[pymethod]
    fn cast_ray(
        &self,
        origin: SfFPoint3,
        dir: SfFPoint3,
        max_toi: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f64)>> {
        let w = self.inner.borrow();
        let ray = SfRay3::new(
            [origin.0, origin.1, origin.2].into(),
            [dir.0, dir.1, dir.2].into(),
        );
        let max = max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(100.0);
        Ok(w.get_ref()
            .cast_ray(&ray, max, true, QueryFilter::default())
            .map(|(ch, toi)| (pack_collider(ch), toi as f64)))
    }

    /// cast_ray_filtered(origin, dir, max_toi, filter)——**带 QueryFilter
    /// 变体**的射线查询（2026-11-17 体素案例拾取报障配套——屏幕中心
    /// 射线先打到动态球 → 拾取落空；filter="only_fixed" 排除动态刚体 =
    /// 地形拾取标准形态）。filter ∈ "default" / "only_fixed" /
    /// "exclude_dynamic" / "only_dynamic" / "exclude_sensors"。
    #[pymethod]
    fn cast_ray_filtered(
        &self,
        origin: SfFPoint3,
        dir: SfFPoint3,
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
        let ray = SfRay3::new(
            [origin.0, origin.1, origin.2].into(),
            [dir.0, dir.1, dir.2].into(),
        );
        let max = max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(100.0);
        Ok(w.get_ref()
            .cast_ray(&ray, max, true, f)
            .map(|(ch, toi)| (pack_collider(ch), toi as f64)))
    }

    /// set_voxel(collider, i, j, k, add)：体素形状**原位编辑**（官方
    /// voxel 案例对齐 2026-11-20——collider.get_mut 自带 modified 脏
    /// 标记，下一步 step 自动刷 broadphase/narrowphase，无需手动
    /// update）。add = 填充(True)/移除(False)；非体素形状 collider 报错。
    #[pymethod]
    fn set_voxel(
        &self,
        collider: u64,
        i: i64,
        j: i64,
        k: i64,
        add: bool,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let ch = unpack_collider(collider);
        let co = w
            .get()
            .colliders
            .get_mut(ch)
            .ok_or_else(|| vm.new_value_error("set_voxel: collider 不存在"))?;
        match co.shape_mut().as_voxels_mut() {
            Some(v) => {
                v.set_voxel(SfIVector3::new(i as i32, j as i32, k as i32), add);
                Ok(())
            }
            None => Err(vm.new_value_error("set_voxel: collider 非体素形状（kind=\"voxels\"）")),
        }
    }

    /// cast_ray_voxel(origin, dir, max_toi=None) -> None | (collider, toi,
    /// normal, voxel_key, voxel_center)：**体素专用射线**（官方 voxel
    /// 案例对齐——broadphase query pipeline + as_voxels predicate 过滤，
    /// 命中 FeatureId::Face → voxel_at_flat_id 直接映射被击中的格；
    /// voxel_center = 世界系格中心（(key+0.5)*size + collider 位姿）。
    /// DDA 自算退役口——物理命中即事实源）。
    #[pymethod]
    fn cast_ray_voxel(
        &self,
        origin: SfFPoint3,
        dir: SfFPoint3,
        max_toi: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f64, (f64, f64, f64), (i64, i64, i64), (f64, f64, f64))>> {
        let w = self.inner.borrow();
        let ray = SfRay3::new(
            [origin.0, origin.1, origin.2].into(),
            [dir.0, dir.1, dir.2].into(),
        );
        let max = max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(100.0);
        // predicate 只查体素形状（球/其他 collider 不吃射线编辑——官方
        // 同款过滤）
        let filter = QueryFilter {
            predicate: Some(&|_, co: &SfCollider| co.shape().as_voxels().is_some()),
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
                // parry voxels 射线（0.31）：**voxel 标识 = hit.subshape
                // （flat_id = chunk_id*512 + 格内序）**——hit.feature 只是
                // 该 voxel AABB 的面 id（与格坐标无关；官方 voxel 案例
                // 的 feature 解码在本版本不适用，2026-11-20 上行探针
                // 实锤：flat_id 1 → 键 (1,0,0) 而非真身 (5,0,0)）
                if let Some(key) = v.voxel_at_flat_id(hit.subshape as u32) {
                    let pos = co.position();
                    let center = pos.rotation * v.voxel_center(key) + pos.translation;
                    let n = hit.normal;
                    return Ok(Some((
                        pack_collider(ch),
                        hit.time_of_impact as f64,
                        (n.x as f64, n.y as f64, n.z as f64),
                        (key.x as i64, key.y as i64, key.z as i64),
                        (center.x as f64, center.y as f64, center.z as f64),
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

    // ── 碰撞体增删（单刚体多碰撞体 = 复合形状的运行时正解）─────────

    /// add_collider(body_handle, collider_builder) -> collider_handle：给
    /// 已有刚体再挂一个碰撞体（box 身 + 两个球拳头）
    #[pymethod]
    fn add_collider(
        &self,
        body_handle: u64,
        collider: PyRef<PyColliderBuilder3D>,
        vm: &VirtualMachine,
    ) -> PyResult<u64> {
        let cb = collider.builder.borrow_mut().take().ok_or_else(|| {
            vm.new_value_error("ColliderBuilder3D 已被消费（add_collider 一次性，重建再挂）")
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

    // ── 软体面（rapier 原生 deformable body）───────────────────────

    /// insert_soft_body(soft_body_builder) -> soft_body_handle
    #[pymethod]
    fn insert_soft_body(
        &self,
        body: PyRef<PySoftBodyBuilder3D>,
        vm: &VirtualMachine,
    ) -> PyResult<u64> {
        let sb = body.builder.borrow_mut().take().ok_or_else(|| {
            vm.new_value_error("SoftBodyBuilder3D 已被消费（重建再插）")
        })?;
        let h = self.inner.borrow_mut().get().insert_soft_body(sb);
        Ok(pack_soft_body(h))
    }

    /// remove_soft_body(soft_body_handle) -> bool
    #[pymethod]
    fn remove_soft_body(&self, soft_body_handle: u64, vm: &VirtualMachine) -> PyResult<bool> {
        self.inner
            .borrow_mut()
            .get()
            .remove_soft_body(unpack_soft_body(soft_body_handle))
            .map(|_| true)
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))
    }

    /// soft_body_particles(soft_body_handle) -> Array：粒子世界位置
    ///（f32 平铺 xyz；每帧调试/实例化数据，句柄出口不产生 PyFloat）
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
            f.extend_from_slice(&[p.x, p.y, p.z]);
        }
        Ok(PyArray::from_f32(vm, &f))
    }

    /// soft_body_cells(soft_body_handle) -> Array[u32]：四面体单元表（平铺 i,j,k,l）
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
        let mut idx: Vec<u32> = Vec::with_capacity(sb.cells().len() * 4);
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

    /// set_particle_position(soft_body_handle, index, (x, y, z))：瞬移粒子
    #[pymethod]
    fn set_particle_position(
        &self,
        soft_body_handle: u64,
        index: u32,
        pos: SfFPoint3,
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
        sb.set_particle_position(index as usize, [pos.0, pos.1, pos.2].into());
        Ok(())
    }

    /// soft_body_velocities(soft_body_handle) -> [(vx, vy, vz), ...]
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
        let vs: Vec<PyObjectRef> = sb
            .particle_velocities()
            .map(|v| vm.new_tuple((v.x, v.y, v.z)).into())
            .collect();
        Ok(vm.ctx.new_list(vs).into())
    }

    /// set_particle_velocity(soft_body_handle, index, (vx, vy, vz))
    /// （风吹布料/爆炸冲击）
    #[pymethod]
    fn set_particle_velocity(
        &self,
        soft_body_handle: u64,
        index: u32,
        vel: SfFPoint3,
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
        sb.set_particle_velocity(index as usize, [vel.0, vel.1, vel.2].into());
        Ok(())
    }

    /// soft_body_particle_count(soft_body_handle) -> int
    #[pymethod]
    fn soft_body_particle_count(
        &self,
        soft_body_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<usize> {
        let w = self.inner.borrow();
        let sb = w
            .get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        Ok(sb.num_particles())
    }

    /// soft_body_volume(soft_body_handle) -> float：当前体积（压力软体
    /// 的充气程度）
    #[pymethod]
    fn soft_body_volume(&self, soft_body_handle: u64, vm: &VirtualMachine) -> PyResult<f32> {
        let w = self.inner.borrow();
        let sb = w
            .get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        Ok(sb.volume())
    }

    /// set_soft_body_volume_factor(soft_body_handle, factor)：运行时改目标
    /// 体积倍率（呼吸/充气放气）
    #[pymethod]
    fn set_soft_body_volume_factor(
        &self,
        soft_body_handle: u64,
        factor: ArgIntoFloat,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let sb = w
            .get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?;
        sb.set_volume_factor(factor.into_float() as f32);
        Ok(())
    }

    // ── 软体运行时：钉点 / 目标点 / 力与冲量 ──────────────────────

    /// set_particle_pinned(sb, index, pinned)：运行时钉住/松开某粒子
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

    /// particle_is_pinned(sb, index) -> bool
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

    /// set_particle_kinematic_target(sb, index, (x, y, z))：给钉住的粒子一个
    /// 目标点（下一步平稳移过去——悬挂物被搬运）
    #[pymethod]
    fn set_particle_kinematic_target(
        &self,
        soft_body_handle: u64,
        index: u32,
        target: SfFPoint3,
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
        sb.set_particle_kinematic_target(index as usize, [target.0, target.1, target.2].into());
        Ok(())
    }

    /// soft_body_apply_force(sb, (fx, fy, fz))：整体持续力（风场）
    #[pymethod]
    fn soft_body_apply_force(
        &self,
        soft_body_handle: u64,
        force: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .add_force([force.0, force.1, force.2].into(), true);
        Ok(())
    }

    /// soft_body_apply_particle_force(sb, index, (fx, fy, fz))：单粒子施力
    #[pymethod]
    fn soft_body_apply_particle_force(
        &self,
        soft_body_handle: u64,
        index: u32,
        force: SfFPoint3,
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
        sb.add_particle_force(index as usize, [force.0, force.1, force.2].into(), true);
        Ok(())
    }

    /// soft_body_apply_impulse(sb, (ix, iy, iz))：整体瞬时冲量（爆炸）
    #[pymethod]
    fn soft_body_apply_impulse(
        &self,
        soft_body_handle: u64,
        impulse: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .soft_bodies
            .get_mut(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .apply_impulse([impulse.0, impulse.1, impulse.2].into(), true);
        Ok(())
    }

    /// soft_body_apply_particle_impulse(sb, index, (ix, iy, iz))
    #[pymethod]
    fn soft_body_apply_particle_impulse(
        &self,
        soft_body_handle: u64,
        index: u32,
        impulse: SfFPoint3,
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
        sb.apply_particle_impulse(index as usize, [impulse.0, impulse.1, impulse.2].into(), true);
        Ok(())
    }

    /// soft_body_reset_forces(sb)：清空累积外力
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

    /// soft_body_mass(sb) -> float / soft_body_center_of_mass(sb) -> (x, y, z)
    #[pymethod]
    fn soft_body_mass(&self, soft_body_handle: u64, vm: &VirtualMachine) -> PyResult<f32> {
        let w = self.inner.borrow();
        Ok(w.get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .mass())
    }

    /// soft_body_center_of_mass(sb) -> (x, y, z)
    #[pymethod]
    fn soft_body_center_of_mass(
        &self,
        soft_body_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<(f32, f32, f32)> {
        let w = self.inner.borrow();
        let c = w
            .get_ref()
            .soft_bodies
            .get(unpack_soft_body(soft_body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 soft_body handle"))?
            .center_of_mass();
        Ok((c.x, c.y, c.z))
    }

    // ── 刚体运行时（力/质量/自由度/运动学目标）────────────────────

    /// apply_force(body_handle, (fx, fy, fz))：持续力（**每帧都要重新施加**）
    #[pymethod]
    fn apply_force(
        &self,
        body_handle: u64,
        force: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.add_force([force.0, force.1, force.2].into(), true);
        Ok(())
    }

    /// add_force_at_point(body_handle, (fx, fy, fz), (px, py, pz))：在世界点
    /// 施力（自带力臂力矩——击打/偏心推力的自然来源）
    #[pymethod]
    fn add_force_at_point(
        &self,
        body_handle: u64,
        force: SfFPoint3,
        point: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.add_force_at_point(
            [force.0, force.1, force.2].into(),
            [point.0, point.1, point.2].into(),
            true,
        );
        Ok(())
    }

    /// apply_torque(body_handle, (tx, ty, tz))：持续力矩（每帧重施加）
    #[pymethod]
    fn apply_torque(
        &self,
        body_handle: u64,
        torque: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.add_torque([torque.0, torque.1, torque.2].into(), true);
        Ok(())
    }

    /// apply_torque_impulse(body_handle, (tx, ty, tz))：角冲量（一次解除）
    #[pymethod]
    fn apply_torque_impulse(
        &self,
        body_handle: u64,
        torque: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.apply_torque_impulse([torque.0, torque.1, torque.2].into(), true);
        Ok(())
    }

    /// apply_impulse_at_point(body_handle, (ix, iy, iz), (px, py, pz))：在
    /// 世界点施加冲量（球棒击球：冲量 + 力臂角冲量）
    #[pymethod]
    fn apply_impulse_at_point(
        &self,
        body_handle: u64,
        impulse: SfFPoint3,
        point: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.apply_impulse_at_point(
            [impulse.0, impulse.1, impulse.2].into(),
            [point.0, point.1, point.2].into(),
            true,
        );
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

    /// angvel(body_handle) -> (wx, wy, wz)：角速度（弧度/秒）
    #[pymethod]
    fn angvel(&self, body_handle: u64, vm: &VirtualMachine) -> PyResult<(f32, f32, f32)> {
        let w = self.inner.borrow();
        let body = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        let a = body.angvel();
        Ok((a.x, a.y, a.z))
    }

    /// mass(body_handle) -> float：刚体总质量（千克；fixed 体为 0）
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

    /// gravity_scale(body_handle) -> float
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
    /// 负数 = 反重力——气球/失重区）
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
    /// "fixed" / "kinematic"）
    #[pymethod]
    fn set_body_type(&self, body_handle: u64, kind: String, vm: &VirtualMachine) -> PyResult<()> {
        let ty = match kind.as_str() {
            "dynamic" => SfRigidBodyType3::Dynamic,
            "fixed" => SfRigidBodyType3::Fixed,
            "kinematic" => SfRigidBodyType3::KinematicPositionBased,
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
    /// 升降台只允许升）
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

    /// set_next_kinematic_translation(body_handle, (x, y, z))：位置式运动学
    /// 的**目标位姿**（下一帧按 dt 插值过去并产生真实速度——推箱/载人的
    /// 正解；直接 set_translation 是瞬移，推不动东西）
    #[pymethod]
    fn set_next_kinematic_translation(
        &self,
        body_handle: u64,
        pos: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_next_kinematic_translation([pos.0, pos.1, pos.2].into());
        Ok(())
    }

    /// set_next_kinematic_rotation(body_handle, (rx, ry, rz))：目标朝向
    /// （欧拉角向量弧度；同 set_rotation 语义）
    #[pymethod]
    fn set_next_kinematic_rotation(
        &self,
        body_handle: u64,
        r: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let body = w
            .get()
            .bodies
            .get_mut(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?;
        body.set_next_kinematic_rotation(
            rapier_starfish_debug::dim3::prelude::rotation_from_angle([r.0, r.1, r.2].into()),
        );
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

    /// set_collider_restitution(handle, coefficient)：改弹性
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

    /// collider_translation(collider_handle) -> (x, y, z)：碰撞体世界位置
    #[pymethod]
    fn collider_translation(
        &self,
        collider_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<(f32, f32, f32)> {
        let w = self.inner.borrow();
        let t = w
            .get_ref()
            .colliders
            .get(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .translation();
        Ok((t.x, t.y, t.z))
    }

    /// collider_aabb(collider_handle) -> (minx, miny, minz, maxx, maxy, maxz)
    /// ：世界系包围盒（视野剔除/范围技判定）
    #[pymethod]
    fn collider_aabb(
        &self,
        collider_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<(f32, f32, f32, f32, f32, f32)> {
        let w = self.inner.borrow();
        let aabb = w
            .get_ref()
            .colliders
            .get(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .compute_aabb();
        Ok((
            aabb.mins.x, aabb.mins.y, aabb.mins.z,
            aabb.maxs.x, aabb.maxs.y, aabb.maxs.z,
        ))
    }

    /// collider_body(collider_handle) -> body_handle | None：反查所属刚体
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

    /// collider_rotation(collider_handle) -> (x, y, z, w)：碰撞体世界姿态
    /// （四元数；挂在刚体上 = 刚体姿态 ⊕ 局部姿态）
    #[pymethod]
    fn collider_rotation(
        &self,
        collider_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<(f32, f32, f32, f32)> {
        let w = self.inner.borrow();
        let q = w
            .get_ref()
            .colliders
            .get(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .rotation();
        Ok((q.x, q.y, q.z, q.w))
    }

    /// set_collider_translation(collider_handle, (x, y, z))：**只挪碰撞体**
    /// （刚体不动——脚底碰撞盒微调、复合形状摆位）
    #[pymethod]
    fn set_collider_translation(
        &self,
        collider_handle: u64,
        translation: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .colliders
            .get_mut(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .set_translation([translation.0, translation.1, translation.2].into());
        Ok(())
    }

    /// set_collider_rotation(collider_handle, (rx, ry, rz))：只转碰撞体
    /// （局部欧拉角弧度）
    #[pymethod]
    fn set_collider_rotation(
        &self,
        collider_handle: u64,
        r: SfFPoint3,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        w.get()
            .colliders
            .get_mut(unpack_collider(collider_handle))
            .ok_or_else(|| vm.new_value_error("collider 句柄无效"))?
            .set_rotation(
                rapier_starfish_debug::dim3::prelude::rotation_from_angle([r.0, r.1, r.2].into()),
            );
        Ok(())
    }

    /// set_collider_shape(collider_handle, builder)：**换形状但保留句柄**
    /// （builder 不消费，可复用）。质量属性随之刷新，局部位姿保持
    #[pymethod]
    fn set_collider_shape(
        &self,
        collider_handle: u64,
        builder: PyRef<PyColliderBuilder3D>,
        vm: &VirtualMachine,
    ) -> PyResult<()> {
        let probe = {
            let b = builder.builder.borrow();
            b.as_ref()
                .ok_or_else(|| vm.new_value_error("ColliderBuilder3D 已被消费"))?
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

    // ── 查询面（射线 / 形状扫掠 / 点投影 / 接触流形）─────────────
    /// cast_ray_and_get_normal(origin, dir, max_toi) -> None |
    /// (handle, 距离, nx, ny, nz)：带表面法线的射线查询（墙面贴附/反弹）
    #[pymethod]
    fn cast_ray_and_get_normal(
        &self,
        origin: SfFPoint3,
        dir: SfFPoint3,
        max_toi: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f64, f32, f32, f32)>> {
        let w = self.inner.borrow();
        let ray = SfRay3::new(
            [origin.0, origin.1, origin.2].into(),
            [dir.0, dir.1, dir.2].into(),
        );
        let max = max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(100.0);
        Ok(w.get_ref()
            .cast_ray_and_get_normal(&ray, max, true, QueryFilter::default())
            .map(|(ch, hit)| {
                let n = hit.normal;
                (
                    pack_collider(ch),
                    hit.time_of_impact as f64,
                    n.x, n.y, n.z,
                )
            }))
    }

    /// cast_shape(pos, vel, shape, rotation=None, max_toi=1.0) -> None |
    /// (handle, 距离, n1x, n1y, n1z)：形状扫掠（子弹/角色胶囊贴地判定
    /// ——比射线粗但不会从细缝漏过）。`shape` 给一个 ColliderBuilder3D
    /// （不被消费，可复用）
    #[pymethod]
    fn cast_shape(
        &self,
        pos: SfFPoint3,
        vel: SfFPoint3,
        shape: PyRef<PyColliderBuilder3D>,
        rotation: OptionalOption<SfFPoint3>,
        max_toi: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f64, f32, f32, f32)>> {
        // builder 不消费：就地造临时 Collider 取形状（SharedShape 可克隆）
        let probe = {
            let b = shape.builder.borrow();
            b.as_ref()
                .ok_or_else(|| vm.new_value_error("ColliderBuilder3D 已被消费"))?
                .build()
        };
        let shared = probe.shared_shape().clone();
        let w = self.inner.borrow();
        let rot = rotation
            .flatten()
            .map(|r| {
                rapier_starfish_debug::dim3::prelude::rotation_from_angle([r.0, r.1, r.2].into())
            })
            .unwrap_or_default();
        let pose = SfPose3::from_parts([pos.0, pos.1, pos.2].into(), rot);
        let options = SfShapeCastOptions3 {
            max_time_of_impact: max_toi.flatten().map(|m| m.into_float() as f32).unwrap_or(1.0),
            ..Default::default()
        };
        Ok(w.get_ref()
            .cast_shape(
                &pose,
                [vel.0, vel.1, vel.2].into(),
                &*shared,
                options,
                QueryFilter::default(),
            )
            .map(|(ch, hit)| {
                let n = hit.normal1;
                (pack_collider(ch), hit.time_of_impact as f64, n.x, n.y, n.z)
            }))
    }

    /// project_point(point, max_dist=None) -> None | (handle, x, y, z, inside)
    /// ：最近点投影（寻路/贴墙/最近敌人）
    #[pymethod]
    fn project_point(
        &self,
        point: SfFPoint3,
        max_dist: OptionalOption<ArgIntoFloat>,
        vm: &VirtualMachine,
    ) -> PyResult<Option<(u64, f32, f32, f32, bool)>> {
        let w = self.inner.borrow();
        let max = max_dist.flatten().map(|m| m.into_float() as f32).unwrap_or(f32::MAX);
        Ok(w.get_ref()
            .project_point(
                [point.0, point.1, point.2].into(),
                max,
                true,
                QueryFilter::default(),
            )
            .map(|(ch, proj)| {
                let p = proj.point;
                (pack_collider(ch), p.x, p.y, p.z, proj.is_inside)
            }))
    }

    /// intersect_point(point) -> [collider_handle, ...]（点选/多层命中）
    #[pymethod]
    fn intersect_point(&self, point: SfFPoint3, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let hits: Vec<PyObjectRef> = w
            .get_ref()
            .intersect_point(
                [point.0, point.1, point.2].into(),
                QueryFilter::default(),
            )
            .map(|(ch, _)| vm.ctx.new_int(pack_collider(ch) as i64).into())
            .collect();
        Ok(vm.ctx.new_list(hits).into())
    }

    /// contact_pair(h1, h2) -> [(px, py, pz, nx, ny, nz, 深度), ...]：两碰撞体
    /// 的接触流形（世界系接触点 + 法线 + 穿透深度）。未接触返回空表
    #[pymethod]
    fn contact_pair(&self, h1: u64, h2: u64, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
        let w = self.inner.borrow();
        let Some(pair) = w
            .get_ref()
            .contact_pair(unpack_collider(h1), unpack_collider(h2))
        else {
            return Ok(vm.ctx.new_list(Vec::new()).into());
        };
        let pos1 = w
            .get_ref()
            .colliders
            .get(unpack_collider(h1))
            .map(|c| *c.position())
            .unwrap_or_default();
        let mut pts: Vec<PyObjectRef> = Vec::new();
        for m in pair.manifolds() {
            let n = m.data.normal;
            for p in m.points.iter() {
                let w1 = pos1 * p.local_p1;
                let obj: PyObjectRef = vm
                    .new_tuple((w1.x, w1.y, w1.z, n.x, n.y, n.z, -p.dist))
                    .into();
                pts.push(obj);
            }
        }
        Ok(vm.ctx.new_list(pts).into())
    }

    /// contact_pairs() -> [(h1, h2, [(px, py, pz, nx, ny, nz, 深度), ...]), ...]：
    /// **当前所有接触对**（全局受力统计 / 落脚点扫描 / 接触音效批处理）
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
                    pts.push(vm.new_tuple((wp.x, wp.y, wp.z, n.x, n.y, n.z, -p.dist)).into());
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
                    pts.push(vm.new_tuple((wp.x, wp.y, wp.z, n.x, n.y, n.z, -p.dist)).into());
                }
            }
            out.push(
                vm.new_tuple((pack_collider(h1), pack_collider(h2), vm.ctx.new_list(pts)))
                    .into(),
            );
        }
        Ok(vm.ctx.new_list(out).into())
    }

    /// intersect_shape(pos, shape, rotation=None) -> [collider_handle, ...]：
    /// **形状重叠查询**（不用扫掠——"这一片区域站着谁"、爆炸范围、
    /// 放置物是否撞墙）。`shape` 给 ColliderBuilder3D，不消费
    #[pymethod]
    fn intersect_shape(
        &self,
        pos: SfFPoint3,
        shape: PyRef<PyColliderBuilder3D>,
        rotation: OptionalOption<SfFPoint3>,
        vm: &VirtualMachine,
    ) -> PyResult<PyObjectRef> {
        let probe = {
            let b = shape.builder.borrow();
            b.as_ref()
                .ok_or_else(|| vm.new_value_error("ColliderBuilder3D 已被消费"))?
                .build()
        };
        let shared = probe.shared_shape().clone();
        let w = self.inner.borrow();
        let rot = rotation
            .flatten()
            .map(|r| rapier_starfish_debug::dim3::prelude::rotation_from_angle([r.0, r.1, r.2].into()))
            .unwrap_or_default();
        let pose = SfPose3::from_parts([pos.0, pos.1, pos.2].into(), rot);
        let hits: Vec<PyObjectRef> = w
            .get_ref()
            .intersect_shape(pose, &*shared, QueryFilter::default())
            .map(|(ch, _)| vm.ctx.new_int(pack_collider(ch) as i64).into())
            .collect();
        Ok(vm.ctx.new_list(hits).into())
    }

    /// alpha() -> float：渲染插值系数（0..1，距上一步的进度）
    #[pymethod]
    fn alpha(&self) -> f32 {
        self.inner.borrow().alpha()
    }

    /// num_bodies() -> int：当前存活的刚体数
    #[pymethod]
    fn num_bodies(&self) -> usize {
        self.inner.borrow().get_ref().bodies.len()
    }

    /// num_colliders() -> int
    #[pymethod]
    fn num_colliders(&self) -> usize {
        self.inner.borrow().get_ref().colliders.len()
    }

    /// set_solver_iterations(n)：约束求解迭代次数（缺省 4；堆叠/长链抖
    /// 的时候先动这个）
    #[pymethod]
    fn set_solver_iterations(&self, n: u32) {
        self.inner
            .borrow_mut()
            .get()
            .integration_parameters
            .num_solver_iterations = n as usize;
    }

    // ── 质量属性 / 刚体开关 ────────────────────────────────────────

    /// center_of_mass(body) -> (x, y, z)：世界系质心（施力点/重心可视化）
    #[pymethod]
    fn center_of_mass(
        &self,
        body_handle: u64,
        vm: &VirtualMachine,
    ) -> PyResult<(f32, f32, f32)> {
        let w = self.inner.borrow();
        let c = w
            .get_ref()
            .bodies
            .get(unpack_body(body_handle))
            .ok_or_else(|| vm.new_value_error("无效的 body handle"))?
            .center_of_mass();
        Ok((c.x, c.y, c.z))
    }

    /// set_additional_mass(body, mass)：改附加质量（载货/卸货、受击变重）；
    /// rapier 无读取口，总重读 `mass(body)`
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

    /// recompute_mass(body)：按当前全部碰撞体重算质量属性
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

    /// dominance_group(body) -> int：支配组（-127..127）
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

    /// set_dominance_group(body, group)：改支配组（玩家推得动箱子、箱子推
    /// 不动玩家 = 组号差）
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
    /// 不参与碰撞与积分，位姿保留）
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

    // ── 多体链（multibody joint）：关节按树串联，逆运动学的前提 ──────

    /// create_multibody_joint(kind, body1, body2, anchor1=, anchor2=,
    /// limits=, motor_velocity=, axis=) -> handle：多体关节
    /// （kind = "revolute" / "prismatic" / "spherical" / "fixed"）。
    /// body1 是父、body2 是子；链根须挂在 fixed 刚体上。成环返回
    /// ValueError（rapier 拒绝非法运动链）。
    #[pymethod]
    fn create_multibody_joint(
        &self,
        args: CreateMultibodyJointArgs3D,
        vm: &VirtualMachine,
    ) -> PyResult<u64> {
        let mut w = self.inner.borrow_mut();
        let b1 = unpack_body(args.body1);
        let b2 = unpack_body(args.body2);
        let axis = args.axis.unwrap_or(SfFPoint3(1.0, 0.0, 0.0));
        let axis: SfVector3 = [axis.0, axis.1, axis.2].into();
        let mut j: SfGenericJoint = match args.kind.as_str() {
            "revolute" => SfRevoluteJointBuilder3::new(axis).into(),
            "prismatic" => SfPrismaticJointBuilder3::new(axis).into(),
            "spherical" => SfSphericalJointBuilder3::new().into(),
            "fixed" => SfFixedJointBuilder3::new().into(),
            other => {
                return Err(vm.new_value_error(format!(
                    "kind 须为 'revolute' / 'prismatic' / 'spherical' / 'fixed'，实际 {other:?}"
                )))
            }
        };
        if let Some(a) = args.anchor1 {
            j.set_local_anchor1([a.0, a.1, a.2].into());
        }
        if let Some(a) = args.anchor2 {
            j.set_local_anchor2([a.0, a.1, a.2].into());
        }
        j.set_contacts_enabled(args.contacts_enabled.unwrap_or(false));
        let main_axis = if args.kind == "prismatic" {
            SfJointAxis3::LinX
        } else {
            SfJointAxis3::AngX
        };
        if let Some(l) = args.limits {
            j.set_limits(main_axis, [l.0, l.1]);
        }
        if let Some(v) = args.motor_velocity {
            j.set_motor_model(main_axis, SfMotorModel3::ForceBased);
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

    /// solve_ik(body, target, angle=None, max_iters=20, damping=1.0,
    ///          offset=None, damp_velocity=True)——雅可比逆运动学：
    /// 把 body 所在链的该节位姿推向 target（米）。`angle` 缺省沿用该节
    /// 当前朝向（只追位置）；`offset` 是刚体自系下要落到 target 的点。
    /// 位移当场应用并同步回刚体，无需等下一帧步进。
    #[pymethod]
    fn solve_ik(&self, args: SolveIkArgs3D, vm: &VirtualMachine) -> PyResult<()> {
        let mut w = self.inner.borrow_mut();
        let world = w.get();
        let body = unpack_body(args.body);
        let Some(link_id) = world.multibody_joints.rigid_body_link(body).copied() else {
            return Err(vm.new_value_error(
                "该刚体不在任何多体链上（先 create_multibody_joint 串联）",
            ));
        };
        let bodies = &world.bodies;
        let Some(mb) = world.multibody_joints.get_multibody_mut(link_id.multibody) else {
            return Err(vm.new_value_error("多体链索引失效"));
        };
        let mut target_world = SfVector3::new(args.target.0, args.target.1, args.target.2);
        let offset = args
            .offset
            .map_or(SfVector3::new(0.0, 0.0, 0.0), |o| {
                SfVector3::new(o.0, o.1, o.2)
            });
        let fixed_rot = args.angle.map(|a| {
            rapier_starfish_debug::dim3::prelude::rotation_from_angle([a.0, a.1, a.2].into())
        });
        let options = SfIkOption3 {
            max_iters: args.max_iters.unwrap_or(20) as usize,
            damping: args.damping.map(|d| d.into_float() as f32).unwrap_or(1.0),
            // 不给 angle 就只解位置：带朝向约束会把"够不到的目标"锁死
            constrained_axes: if fixed_rot.is_some() {
                SfJointAxesMask3::all()
            } else {
                SfJointAxesMask3::LIN_X | SfJointAxesMask3::LIN_Y | SfJointAxesMask3::LIN_Z
            },
            ..Default::default()
        };
        // 带 offset 时解两遍：第一遍按当前朝向反推刚体原点，第二遍用解出
        // 的朝向修正（否则末端点会偏移 ≈ |offset|·Δ角）
        let twice = offset.length_squared() > 0.0;
        let branch = mb.kinematic_branch(link_id.id);
        // 输入侧距离约束（同 2D）：目标超出臂展时先拉回可达球
        {
            let (root, reach) = chain_root_and_reach_3d(mb, &branch, offset);
            target_world = clamp_target_to_reach_3d(target_world, root, reach);
        }
        // 起始先把历史越限量拉回限位（修复前跑出来的姿态可能已在限位外，
        // 不先归位则第一步就与限位约束对拽）
        {
            let mut pre = SfDVector3::zeros(mb.ndofs());
            let mut scratch = vec![false; mb.num_links()];
            clamp_ik_disp_to_limits(mb, &branch, pre.as_mut_slice(), &mut scratch);
            if pre.iter().any(|v| *v != 0.0) {
                mb.apply_displacements(pre.as_slice());
                mb.forward_kinematics(bodies, true);
            }
        }
        for _ in 0..if twice { 2 } else { 1 } {
            let cur_rot = mb
                .link(link_id.id)
                .map(|l| l.local_to_world().rotation)
                .unwrap_or_default();
            let rot = fixed_rot.unwrap_or(cur_rot);
            let target_pose = SfPose3::from_parts(target_world - rot * offset, rot);
            // 主动集重解：顶到限位的关节冻结后重解，让剩下的关节补上
            let mut blocked = vec![false; mb.num_links()];
            for _pass in 0..4 {
                let mut disp = SfDVector3::zeros(mb.ndofs());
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
}


#[pyclass(with(Constructor))]
impl PyLineSink3D {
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

impl Constructor for PyLineSink3D {
    type Args = ();

    fn py_new(
        _cls: &Py<PyType>,
        args: Self::Args,
        _vm: &VirtualMachine,
    ) -> PyResult<Self> {
        Ok(Self {
            inner: RefCell::new(SfLineSink::new()),
        })
    }
}

// 调试渲染控制面无实例方法面（内容位集构造期定格）——空 impl 块归属

#[pyclass(with(Constructor))]
impl PyDebugDraw3D {}


#[pyclass(with(Constructor))]
impl PyDebugLinesRenderer3D {
    /// set_mvp(mat4)：**显式 MVP 直写**（2026-11-17 线框对齐原语——
    /// 与主绘制自管相机共用同一矩阵的绝对对齐口：主管线 uniform 喂什么
    /// 这里就画什么；优先于 lookat/全局跟随）。每帧调用即每帧跟随。
    #[pymethod]
    fn set_mvp(
        &self,
        m: PyRef<crate::rpy::pygame::math::math::PyMat4>,
    ) {
        *self.explicit_mvp.borrow_mut() = Some((*m).clone());
        self.camera_epoch.set(self.camera_epoch.get() + 1);
        self.follow_global.set(false);
    }

    /// set_camera_lookat(eye, target, fov)：look-at 透视相机（fov =
    /// 垂直视场角**弧度**；下次 draw_debug_3d 生效，视口宽高比自动跟随）
    #[pymethod]
    fn set_camera_lookat(&self, eye: SfFPoint3, target: SfFPoint3, fov: ArgIntoFloat) {
        let mut c = self.camera.borrow_mut();
        c.eye = [eye.0, eye.1, eye.2];
        c.target = [target.0, target.1, target.2];
        c.fov_y = fov.into_float() as f32;
        drop(c);
        self.camera_epoch.set(self.camera_epoch.get() + 1);
        self.follow_global.set(false); // 显式相机优先（全局跟随解除）
    }

    /// follow_global_camera(enable=True)：切全局相机跟随（渲染架构
    /// 批次 B）——draw 前同步引擎呈现 MVP（present_fit ×
    /// Camera::ndc_mvp；2026-12-03 会话相机退役后即恒缺省域）。再调
    /// set_camera_lookat 即解除。
    #[pymethod]
    fn follow_global_camera(&self, enable: rustpython_vm::function::OptionalOption<bool>) {
        // OptionalOption 坑族根修（2026-11-24）——见 pygame/time.rs tick 注
        self.follow_global.set(enable.flatten().unwrap_or(true));
    }
}

// ── 模块级自由函数（mod.rs 的 #[pymodule] 面委托目标）──────────────

/// collect(world, draw, sink)：物理状态 → 线段流（每帧渲染前调用；
/// sink 内部先清后收，零分配复用）
pub(crate) fn collect(
    world: PyRef<PyPhysicsWorld3D>,
    draw: PyRef<PyDebugDraw3D>,
    sink: PyRef<PyLineSink3D>,
) {
    sf_collect(
        &world.inner.borrow(),
        &mut draw.inner.borrow_mut(),
        &mut sink.inner.borrow_mut(),
    );
}

/// draw_debug_3d(renderer, sink)（`t.draw_debug_3d(renderer, sink)` 的
/// 本体，t = `with screen.render()` 的会话对象）：GPU 惰性装配 + look-at
/// 相机跟随（调用时点尺寸快照）→ 经活跃会话排程延迟叠加（引擎泛型
/// `RenderPass::defer_overlay`——零 rapier 感知）。**3D 通道带深度附件**
/// （with_pass depth=true——3D 线管线硬契约，与 2D 相反）；深度附件每
/// 上下文一条，本通道执行于游戏会话全部 pass 收口之后（deferred），独占
/// 无冲突。每帧一次。
pub(crate) fn draw_debug_3d(
    renderer: PyRef<PyDebugLinesRenderer3D>,
    sink: PyRef<PyLineSink3D>,
    vm: &VirtualMachine,
) -> PyResult<()> {
    // 会话探针先行（同 draw_ui/draw_debug——会话外调用先报错）
    starfish_pygame::render::session::with_screen(|_| {}).map_err(|_| {
        vm.new_type_error(
            "draw_debug_3d 须在 `with screen.render():` 会话块内调用（t = 会话对象）",
        )
    })?;
    let screen = starfish_pygame::display::get_screen();
    let samples = screen.sample_count();
    let size = starfish_pygame::render::DrawTarget::size(screen);
    let gpu = starfish_pygame::render::gpu_info().ok_or_else(|| {
        vm.new_runtime_error("GPU 未就绪：须在 pygame.display.set_mode 之后调用")
    })?;
    draw_debug_3d_generic(
        renderer,
        sink,
        samples,
        size,
        // 全局跟随 MVP 与主绘制同一映射（Screen 无会话相机 2026-12-03 →
        // NDC 恒等；letterbox 拟合由下方 fit 因子承担）
        starfish_pygame::camera::Camera::ndc_mvp().to_cols_array_2d(),
        // 显式 MVP 的组合因子（2D bd295f1 镜像——主管线 write_camera_mvp
        // 同款：present_fit × 相机；屏 letterbox 漂移两链同步跟随）
        screen.present_fit().to_cols_array_2d(),
        false,
        &gpu,
        |boxed| {
        starfish_pygame::render::session::with_screen(|pass| {
            pass.defer_overlay(boxed);
        })
        .expect("会话探针刚确认存在（同栈同步，无中途收口路径）");
    })
}

/// Surface 变体（`t.draw_debug_3d(renderer, sink)`，t = `with surf.render()`
/// 会话对象）——排程到本面 flush 收口（画中画物理动画）。样本数 = 1
/// （离屏面无 MSAA），**表面须 `depth_buffer=True` 创建**（3D 线管线
/// 深度通道硬契约——无深度面 wgpu 校验 panic，错误信息已指路）。
pub(crate) fn draw_debug_3d_on_surface(
    renderer: PyRef<PyDebugLinesRenderer3D>,
    sink: PyRef<PyLineSink3D>,
    surface: &starfish_pygame::render::Surface,
    vm: &VirtualMachine,
) -> PyResult<()> {
    let gpu = starfish_pygame::render::gpu_info().ok_or_else(|| {
        vm.new_runtime_error("GPU 未就绪：须在 pygame.display.set_mode 之后调用")
    })?;
    draw_debug_3d_generic(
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

/// draw_debug_3d 本体（调度泛化，批次 48）：GPU 惰性装配（**按
/// (样本数, 目标系) 分槽**——管线按 (color_format, sample_count) 分套
/// 是 wgpu 硬约束：Screen = 交换链格式 access / Surface = Rgba8Unorm
/// 离屏 access，交换链格式随平台漂移不得跨目标复用）+ look-at 相机
/// 跟随（viewport/epoch 脏置）→ 经 schedule 排程（Screen = present
/// 收口 / Surface = flush 收口）。深度通道契约同前。
fn draw_debug_3d_generic(
    renderer: PyRef<PyDebugLinesRenderer3D>,
    sink: PyRef<PyLineSink3D>,
    samples: u32,
    size: (u32, u32),
    follow_mvp: [[f32; 4]; 4],
    present_fit: [[f32; 4]; 4],
    offscreen: bool,
    gpu: &starfish_pygame::render::GpuInfo,
    schedule: impl FnOnce(Box<dyn FnOnce(&mut starfish_pygame::render::OverlayCtx) + 'static>),
) -> PyResult<()> {
    // 按目标系选 access：离屏 = Rgba8Unorm（Surface 恒此格式）/ 主屏 =
    // 交换链格式（Web/macOS Bgra8、Windows Rgba8——按 access 默认值建）
    let access = if offscreen {
        gpu.offscreen_access.clone()
    } else {
        gpu.access.clone()
    };
    {
        let mut slots = renderer.states.borrow_mut();
        let slot = match slots.iter_mut().find(|(k, _)| (k.0, k.1) == (samples, offscreen)) {
            Some(slot) => slot,
            None => {
                slots.push((
                    (samples, offscreen),
                    RendererGpu3D {
                        renderer: SfDebugLinesRenderer::new(&access, samples),
                        access,
                        viewport: (0, 0),
                        camera_epoch: 0,
                    },
                ));
                slots.last_mut().expect("槽刚 push")
            }
        };
        let st = &mut slot.1;
        let camera = renderer.camera.borrow();
        if let Some(m) = renderer.explicit_mvp.borrow().as_ref() {
            // 显式 MVP 直写（最高优先——主管线同矩阵绝对对齐）。每帧
            // 直写 + 组合 present_fit（2D 同款——屏 letterbox 与
            // write_camera_mvp 同域：逻辑==物理恒等，Android 窗口化
            // letterbox 统一收进；fit 漂移两链同步跟随不掉队）
            let composed = (glam::Mat4::from_cols_array_2d(&present_fit)
                * m.0.get())
            .to_cols_array_2d();
            st.renderer.set_camera_mvp(&st.access, composed);
            st.viewport = size;
            st.camera_epoch = renderer.camera_epoch.get();
        } else if renderer.follow_global.get() {
            // 全局相机跟随（批次 B）：每帧同步引擎全局 MVP（两段式：
            // present_fit × 屏上相机——与主绘制 pack 段同一组合）
            let composed = glam::Mat4::from_cols_array_2d(&present_fit)
                * glam::Mat4::from_cols_array_2d(&follow_mvp);
            st.renderer.set_camera_mvp(&st.access, composed.to_cols_array_2d());
            st.viewport = size;
            st.camera_epoch = renderer.camera_epoch.get();
        } else if st.viewport != size || st.camera_epoch != renderer.camera_epoch.get() {
            st.renderer.set_camera_lookat(
                &st.access,
                camera.eye,
                camera.target,
                camera.fov_y,
                size,
            );
            st.viewport = size;
            st.camera_epoch = renderer.camera_epoch.get();
        }
    }
    // 排程（PyRef 'static——闭包持引用计数，present/flush 时段解引用载荷；
    // 主线程单线程契约下无并发借用）
    let key = (samples, offscreen);
    schedule(Box::new(move |octx| {
        let mut slots = renderer.states.borrow_mut();
        if let Some(slot) = slots.iter_mut().find(|(k, _)| *k == key) {
            let sink_ref = sink.inner.borrow();
            // 3D 通道契约：**带深度附件**（与 2D 的 false 相反）
            octx.with_pass("rapier_debug_3d", true, |pass| {
                slot.1.renderer.draw(&slot.1.access, pass, &sink_ref);
            });
        }
    }));
    Ok(())
}

