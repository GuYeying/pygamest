//! pygame_ozz —— 3D 骨骼动画绑定（独立顶层 Python 模块：`import pygame_ozz`）。
//!
//! 对应 `pygame_ozz` crate v0.2 的句柄类型：`Skeleton` / `Clip` / `Sampler` /
//! `Pose` / `Mask` / `Transition` / `Layer` / `MotionExtractor`，
//! 混合入口只有 `blend`（两层）和 `fold`（N 层）。
//!
//! ⚠️ 工具链：上游 ozz 使用 `std::simd`——**需 nightly rustc 构建**。
//! feature `ozz` 门控（不在 default）。
#![allow(unused_imports)]
use rustpython_derive::{pymodule, pyclass, FromArgs};
use rustpython_vm::{
    PyObjectRef, Py, PyPayload, PyRef, PyResult, VirtualMachine,
    types::Constructor, builtins::PyType,
};
use std::cell::RefCell;

#[pymodule(name = "pygame_ozz")]
pub mod pygame_ozz {
    use rustpython_derive::{pyclass, FromArgs};
    use rustpython_vm::{
        function::ArgIntoFloat, PyObjectRef, Py, PyPayload, PyRef, PyResult, VirtualMachine,
        types::Constructor, builtins::PyType,
    };
    use rustpython_vm::builtins::{PyBytesRef, PyDict, PyStrRef};
    use rustpython_vm::TryFromObject;
    use ::pygame_ozz as ozz;
    use std::cell::RefCell;
    use std::sync::Arc;

    use crate::rpy::pygame::render::render::{ArrayDtype, PyArray};

    // ---------- 小工具 ----------

    fn floats(obj: PyObjectRef, vm: &VirtualMachine) -> PyResult<Vec<f32>> {
        if let Some(a) = obj.downcast_ref::<PyArray>() {
            if !matches!(a.dtype, ArrayDtype::F32) {
                return Err(vm.new_type_error(format!(
                    "要 f32 的 Array（得 {}）",
                    a.dtype.name()
                )));
            }
            return Ok(a.to_f32_vec());
        }
        let v: Vec<f64> =
            vm.extract_elements_with(&obj, |o| f64::try_from_object(vm, o.to_owned()))?;
        Ok(v.into_iter().map(|x| x as f32).collect())
    }

    fn opt_usize(obj: &Option<PyObjectRef>, default: usize, vm: &VirtualMachine) -> PyResult<usize> {
        match obj {
            None => Ok(default),
            Some(o) if vm.is_none(o) => Ok(default),
            Some(o) => usize::try_from_object(vm, o.to_owned()),
        }
    }

    fn opt_str(obj: &Option<PyObjectRef>, default: &str, vm: &VirtualMachine) -> PyResult<String> {
        match obj {
            None => Ok(default.to_owned()),
            Some(o) if vm.is_none(o) => Ok(default.to_owned()),
            Some(o) => o
                .clone()
                .str(vm)
                .map(|s| s.to_string())
                .map_err(|_| vm.new_type_error("要字符串")),
        }
    }

    fn parse_mode(s: &str, vm: &VirtualMachine) -> PyResult<ozz::BlendMode> {
        match s {
            "override" => Ok(ozz::BlendMode::Override),
            "additive" => Ok(ozz::BlendMode::Additive),
            other => Err(vm.new_value_error(format!(
                "mode 只能是 \"override\" / \"additive\"，收到 {other:?}"
            ))),
        }
    }

    fn arg_err(vm: &VirtualMachine, e: ozz::Error) -> rustpython_vm::builtins::PyBaseExceptionRef {
        let msg = e.to_string();
        match e {
            ozz::Error::BoneNotFound(_)
            | ozz::Error::Empty
            | ozz::Error::JointOutOfRange { .. }
            | ozz::Error::InvalidLocals { .. }
            | ozz::Error::MaxBonesExceeded { .. }
            | ozz::Error::JointCountMismatch { .. }
            | ozz::Error::SkeletonMismatch { .. }
            | ozz::Error::OutBufferMismatch => vm.new_value_error(msg),
            ozz::Error::Ozz(_) => vm.new_runtime_error(msg),
        }
    }

    // ---------- Pose ----------

    /// Pose —— 一帧局部 TRS 快照（不带骨架，只记骨数 + 骨架指纹）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "Pose", unhashable = true)]
    pub(crate) struct PyPose {
        pub(crate) inner: RefCell<ozz::Pose>,
    }

    impl std::fmt::Debug for PyPose {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let p = self.inner.borrow();
            write!(f, "Pose(<{} joints>)", p.n_joints())
        }
    }

    #[pyclass]
    impl PyPose {
        /// n_joints() -> int
        #[pymethod]
        fn n_joints(&self) -> usize {
            self.inner.borrow().n_joints()
        }

        /// skel_id() -> int：骨架指纹
        #[pymethod]
        fn skel_id(&self) -> u64 {
            self.inner.borrow().skel_id()
        }

        /// joint(i) -> tuple[float x10]：t3 r4 s3
        #[pymethod]
        fn joint(&self, i: usize, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let trs = self
                .inner
                .borrow()
                .joint(i)
                .map_err(|e| arg_err(vm, e))?;
            let a = trs.to_array();
            let items: Vec<PyObjectRef> = a.iter().map(|v| vm.ctx.new_float(*v as f64).into()).collect();
            Ok(vm.ctx.new_tuple(items).into())
        }

        /// set_joint(i, values)：values 是 10 个数（t3 r4 s3）
        #[pymethod]
        fn set_joint(&self, i: usize, values: PyObjectRef, vm: &VirtualMachine) -> PyResult<()> {
            let v = floats(values, vm)?;
            if v.len() != 10 {
                return Err(vm.new_value_error(format!("set_joint 要 10 个数，收到 {}", v.len())));
            }
            self.inner
                .borrow_mut()
                .set_joint(i, ozz::JointTrs::from_slice(&v))
                .map_err(|e| arg_err(vm, e))
        }

        /// to_locals() -> Array[f32]：AoS，每骨 10 个数
        #[pymethod]
        fn to_locals(&self, vm: &VirtualMachine) -> PyObjectRef {
            PyArray::from_f32(vm, &self.inner.borrow().to_locals())
        }

        /// copy_from(other)：整份覆写
        #[pymethod]
        fn copy_from(&self, other: PyRef<PyPose>, vm: &VirtualMachine) -> PyResult<()> {
            let src = other.inner.borrow();
            self.inner.borrow_mut().copy_from(&src).map_err(|e| arg_err(vm, e))
        }
    }

    // ---------- Skeleton ----------

    /// Skeleton —— 骨架锚点。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "Skeleton", unhashable = true)]
    pub(crate) struct PySkeleton {
        pub(crate) inner: Arc<ozz::Skeleton>,
    }

    impl std::fmt::Debug for PySkeleton {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Skeleton(<{} joints>)", self.inner.num_joints())
        }
    }

    #[derive(FromArgs)]
    pub(crate) struct MaskArgs {
        names: PyObjectRef,
        #[pyarg(any, optional)]
        feather: Option<PyObjectRef>,
    }

    #[derive(FromArgs)]
    pub(crate) struct MaskNewArgs {
        skel: PyRef<PySkeleton>,
        #[pyarg(any, optional)]
        names: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        feather: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        weights: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        default: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        root: Option<PyObjectRef>,
    }

    #[pyclass]
    impl PySkeleton {
        /// from_bytes(bytes) -> Skeleton：ozz skeleton archive
        #[pystaticmethod]
        fn from_bytes(bytes: PyBytesRef, vm: &VirtualMachine) -> PyResult<PyRef<Self>> {
            match ozz::Skeleton::from_bytes(bytes.as_bytes()) {
                Ok(s) => Ok(PySkeleton { inner: Arc::new(s) }.into_ref(&vm.ctx)),
                Err(e) => Err(arg_err(vm, e)),
            }
        }

        /// from_bones(bones) -> Skeleton：modelparse 的 mesh()["bones"]
        #[pystaticmethod]
        fn from_bones(bones: PyObjectRef, vm: &VirtualMachine) -> PyResult<PyRef<Self>> {
            let joints = bone_joints(bones, vm)?;
            match ozz::Skeleton::from_bones(&joints) {
                Ok(s) => Ok(PySkeleton { inner: Arc::new(s) }.into_ref(&vm.ctx)),
                Err(e) => Err(arg_err(vm, e)),
            }
        }

        #[pymethod]
        fn num_joints(&self) -> usize {
            self.inner.num_joints()
        }

        /// id() -> int：骨架指纹（骨名序列 + 父索引）
        #[pymethod]
        fn id(&self) -> u64 {
            self.inner.id()
        }

        #[pymethod]
        fn joint_names(&self, vm: &VirtualMachine) -> PyObjectRef {
            let items: Vec<PyObjectRef> = self
                .inner
                .joint_names()
                .iter()
                .map(|s| vm.ctx.new_str(s.clone()).into())
                .collect();
            vm.ctx.new_list(items).into()
        }

        #[pymethod]
        fn joint_parents(&self, vm: &VirtualMachine) -> PyObjectRef {
            let items: Vec<PyObjectRef> = self
                .inner
                .joint_parents()
                .iter()
                .map(|p| vm.ctx.new_int(*p as i64).into())
                .collect();
            vm.ctx.new_list(items).into()
        }

        /// joint_index(name) -> int | None
        #[pymethod]
        fn joint_index(&self, name: PyStrRef, vm: &VirtualMachine) -> PyObjectRef {
            let s = name.to_str().unwrap_or("");
            match self.inner.joint_index(s) {
                Some(i) => vm.ctx.new_int(i as i64).into(),
                None => vm.ctx.none(),
            }
        }

        /// rest_pose() -> Pose
        #[pymethod]
        fn rest_pose(&self, vm: &VirtualMachine) -> PyRef<PyPose> {
            PyPose {
                inner: RefCell::new(self.inner.rest_pose()),
            }
            .into_ref(&vm.ctx)
        }

        /// check(pose)：骨数 / 骨架指纹不符直接抛 ValueError
        #[pymethod]
        fn check(&self, pose: PyRef<PyPose>, vm: &VirtualMachine) -> PyResult<()> {
            self.inner.check(&pose.inner.borrow()).map_err(|e| arg_err(vm, e))
        }

        /// mask(names, feather=1) -> Mask
        #[pymethod]
        fn mask(&self, args: MaskArgs, vm: &VirtualMachine) -> PyResult<PyRef<PyMask>> {
            let names: Vec<String> =
                vm.extract_elements_with(&args.names, |o| Ok(o.str(vm)?.to_string()))?;
            let feather = opt_usize(&args.feather, 1, vm)? as u32;
            let refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            match self.inner.mask(&refs, feather) {
                Ok(m) => Ok(PyMask { inner: Arc::new(m) }.into_ref(&vm.ctx)),
                Err(e) => Err(arg_err(vm, e)),
            }
        }

        /// mask_indices(indices, feather=1) -> Mask：按骨索引建，省掉名字查找
        #[pymethod]
        fn mask_indices(
            &self,
            indices: PyObjectRef,
            feather: Option<PyObjectRef>,
            vm: &VirtualMachine,
        ) -> PyResult<PyRef<PyMask>> {
            let idx: Vec<usize> = vm.extract_elements_with(&indices, |o| {
                usize::try_from_object(vm, o.clone())
                    .map_err(|_| vm.new_type_error("indices 要整数序列".to_owned()))
            })?;
            let feather = opt_usize(&feather, 1, vm)? as u32;
            match self.inner.mask_indices(&idx, feather) {
                Ok(m) => Ok(PyMask { inner: Arc::new(m) }.into_ref(&vm.ctx)),
                Err(e) => Err(arg_err(vm, e)),
            }
        }

        /// model_matrices(pose) -> Array[f32]：每骨 16 f32 列主序
        #[pymethod]
        fn model_matrices(&self, pose: PyRef<PyPose>, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let vals = self
                .inner
                .model_matrices(&pose.inner.borrow())
                .map_err(|e| arg_err(vm, e))?;
            Ok(PyArray::from_f32(vm, &vals))
        }

        /// model_matrices_padded(pose, max_bones) -> Array[f32]
        #[pymethod]
        fn model_matrices_padded(
            &self,
            pose: PyRef<PyPose>,
            max_bones: usize,
            vm: &VirtualMachine,
        ) -> PyResult<PyObjectRef> {
            let vals = self
                .inner
                .model_matrices_padded(&pose.inner.borrow(), max_bones)
                .map_err(|e| arg_err(vm, e))?;
            Ok(PyArray::from_f32(vm, &vals))
        }

        /// joint_positions_xy(pose) -> Array[f32]：平铺 x, y
        #[pymethod]
        fn joint_positions_xy(&self, pose: PyRef<PyPose>, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let vals = self
                .inner
                .joint_positions_xy(&pose.inner.borrow())
                .map_err(|e| arg_err(vm, e))?;
            Ok(PyArray::from_f32(vm, &vals))
        }

        /// joint_bounds_xy(pose) -> (minx, miny, maxx, maxy)
        #[pymethod]
        fn joint_bounds_xy(&self, pose: PyRef<PyPose>, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let (x0, y0, x1, y1) = self
                .inner
                .joint_bounds_xy(&pose.inner.borrow())
                .map_err(|e| arg_err(vm, e))?;
            Ok(vm
                .new_tuple((x0 as f64, y0 as f64, x1 as f64, y1 as f64))
                .into())
        }

        /// joint_basis_2d(pose) -> Array[f32]：每骨 6 个数（位 x,y + x/y 基方向）
        #[pymethod]
        fn joint_basis_2d(&self, pose: PyRef<PyPose>, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let vals = self
                .inner
                .joint_basis_2d(&pose.inner.borrow())
                .map_err(|e| arg_err(vm, e))?;
            Ok(PyArray::from_f32(vm, &vals))
        }
    }

    // ---------- Mask ----------

    /// Mask —— 每骨空间权重。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "Mask", unhashable = true)]
    pub(crate) struct PyMask {
        pub(crate) inner: Arc<ozz::Mask>,
    }

    impl std::fmt::Debug for PyMask {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Mask(<{} joints>)", self.inner.n_joints())
        }
    }

    #[pyclass(with(Constructor))]
    impl PyMask {
        #[pymethod]
        fn n_joints(&self) -> usize {
            self.inner.n_joints()
        }

        #[pymethod]
        fn weight(&self, joint: usize) -> f32 {
            self.inner.weight(joint)
        }

        #[pymethod]
        fn names(&self, vm: &VirtualMachine) -> PyObjectRef {
            let items: Vec<PyObjectRef> = self
                .inner
                .names()
                .iter()
                .map(|s| vm.ctx.new_str(s.clone()).into())
                .collect();
            vm.ctx.new_list(items).into()
        }

        /// weights_array() -> Array[f32]：整张表导出来看（调试用）
        #[pymethod]
        fn weights_array(&self, vm: &VirtualMachine) -> PyObjectRef {
            let vals: Vec<f32> = (0..self.inner.n_joints())
                .map(|j| self.inner.weight(j))
                .collect();
            PyArray::from_f32(vm, &vals)
        }
    }

    impl Constructor for PyMask {
        type Args = MaskNewArgs;

        fn py_new(_cls: &Py<PyType>, args: Self::Args, vm: &VirtualMachine) -> PyResult<Self> {
            let mut table_owned: Vec<(String, f32)> = Vec::new();
            if let Some(obj) = args.weights {
                let d = obj.downcast_ref::<PyDict>().ok_or_else(|| {
                    vm.new_type_error("weights 要 dict[str, float]".to_owned())
                })?;
                for (k, v) in d.items_vec() {
                    let name = k.str(vm)?.to_string();
                    let w = f64::try_from_object(vm, v.clone())
                        .map_err(|_| vm.new_type_error(format!("weights[{name}] 要数字")))?;
                    table_owned.push((name, w as f32));
                }
            }
            let names: Vec<String> = match &args.names {
                Some(o) => vm.extract_elements_with(o, |x| Ok(x.str(vm)?.to_string()))?,
                None => Vec::new(),
            };
            let feather = opt_usize(&args.feather, 0, vm)? as u32;
            let default = match &args.default {
                Some(o) => f64::try_from_object(vm, o.clone())? as f32,
                None => 0.0,
            };
            let root = match &args.root {
                Some(o) => Some(o.str(vm)?.to_string()),
                None => None,
            };

            let name_refs: Vec<&str> = names.iter().map(|s| s.as_str()).collect();
            let table: Vec<(&str, f32)> =
                table_owned.iter().map(|(s, w)| (s.as_str(), *w)).collect();
            let spec = ozz::MaskSpec {
                names: &name_refs,
                indices: &[],
                feather,
                table: &table,
                default,
                root: root.as_deref(),
            };
            match ozz::Mask::build(&args.skel.inner, &spec) {
                Ok(m) => Ok(PyMask { inner: Arc::new(m) }),
                Err(e) => Err(arg_err(vm, e)),
            }
        }
    }

    // ---------- Clip / Sampler ----------

    /// Clip —— 关键帧资产（可设 loop）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "Clip", unhashable = true)]
    pub(crate) struct PyClip {
        pub(crate) inner: RefCell<ozz::Clip>,
    }

    impl std::fmt::Debug for PyClip {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let c = self.inner.borrow();
            write!(f, "Clip(<{:.3}s, loop={}>)", c.duration(), c.is_loop())
        }
    }

    #[derive(FromArgs)]
    pub(crate) struct ClipFromBytesArgs {
        bytes: PyBytesRef,
        skel: PyRef<PySkeleton>,
        #[pyarg(any, optional)]
        r#loop: Option<PyObjectRef>,
    }

    #[derive(FromArgs)]
    pub(crate) struct ClipFromBakedArgs {
        skel: PyRef<PySkeleton>,
        baked: PyObjectRef,
        #[pyarg(any, optional)]
        r#loop: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        name: Option<PyObjectRef>,
    }

    #[pyclass]
    impl PyClip {
        /// from_bytes(bytes, skel, loop=True) -> Clip
        #[pystaticmethod]
        fn from_bytes(args: ClipFromBytesArgs, vm: &VirtualMachine) -> PyResult<PyRef<Self>> {
            let looped = match &args.r#loop {
                None => true,
                Some(o) => !vm.is_none(o) && o.clone().is_true(vm)?,
            };
            match ozz::Clip::from_bytes(args.bytes.as_bytes(), &args.skel.inner, looped) {
                Ok(c) => Ok(PyClip {
                    inner: RefCell::new(c),
                }
                .into_ref(&vm.ctx)),
                Err(e) => Err(arg_err(vm, e)),
            }
        }

        /// from_baked(skel, baked, loop=True) -> Clip：baked 是 modelparse bake() 的返回
        #[pystaticmethod]
        fn from_baked(args: ClipFromBakedArgs, vm: &VirtualMachine) -> PyResult<PyRef<Self>> {
            let looped = match &args.r#loop {
                None => true,
                Some(o) => !vm.is_none(o) && o.clone().is_true(vm)?,
            };
            let name = opt_str(&args.name, "", vm)?;
            let times = floats(
                args.baked
                    .get_item("times", vm)
                    .map_err(|_| vm.new_value_error("baked 缺 'times'（要 bake() 的返回）"))?,
                vm,
            )?;
            let locals = floats(
                args.baked
                    .get_item("locals", vm)
                    .map_err(|_| vm.new_value_error("baked 缺 'locals'（要 bake() 的返回）"))?,
                vm,
            )?;
            match ozz::Clip::from_samples(&args.skel.inner, &name, &times, &locals, looped) {
                Ok(c) => Ok(PyClip {
                    inner: RefCell::new(c),
                }
                .into_ref(&vm.ctx)),
                Err(e) => Err(arg_err(vm, e)),
            }
        }

        #[pymethod]
        fn duration(&self) -> f32 {
            self.inner.borrow().duration()
        }

        #[pymethod]
        fn num_tracks(&self) -> usize {
            self.inner.borrow().num_tracks()
        }

        #[pymethod]
        fn is_loop(&self) -> bool {
            self.inner.borrow().is_loop()
        }

        #[pymethod]
        fn set_loop(&self, on: PyObjectRef, vm: &VirtualMachine) -> PyResult<()> {
            self.inner.borrow_mut().set_loop(on.is_true(vm)?);
            Ok(())
        }

        /// sampler() -> Sampler：开一个播放实例
        #[pymethod]
        fn sampler(&self, vm: &VirtualMachine) -> PyRef<PySampler> {
            PySampler {
                inner: RefCell::new(self.inner.borrow().sampler()),
            }
            .into_ref(&vm.ctx)
        }
    }

    /// Sampler —— 采样开关（phase → Pose）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "Sampler", unhashable = true)]
    pub(crate) struct PySampler {
        pub(crate) inner: RefCell<ozz::Sampler>,
    }

    impl std::fmt::Debug for PySampler {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Sampler(<{} joints>)", self.inner.borrow().num_joints())
        }
    }

    #[pyclass]
    impl PySampler {
        /// pose(phase) -> Pose：loop 时自动取模
        #[pymethod]
        fn pose(&self, phase: ArgIntoFloat, vm: &VirtualMachine) -> PyResult<PyRef<PyPose>> {
            let p = self
                .inner
                .borrow_mut()
                .pose(phase.into_float() as f32)
                .map_err(|e| arg_err(vm, e))?;
            Ok(PyPose {
                inner: RefCell::new(p),
            }
            .into_ref(&vm.ctx))
        }

        #[pymethod]
        fn duration(&self) -> f32 {
            self.inner.borrow().duration()
        }

        #[pymethod]
        fn is_loop(&self) -> bool {
            self.inner.borrow().is_loop()
        }

        #[pymethod]
        fn set_loop(&self, on: PyObjectRef, vm: &VirtualMachine) -> PyResult<()> {
            self.inner.borrow_mut().set_loop(on.is_true(vm)?);
            Ok(())
        }

        /// phase_at(seconds) -> float
        #[pymethod]
        fn phase_at(&self, seconds: ArgIntoFloat) -> f32 {
            self.inner.borrow().phase_at(seconds.into_float() as f32)
        }

        /// advance(dt) -> float：推进内部时间并返回相位（速度用 set_speed 设）
        #[pymethod]
        fn advance(&self, dt: ArgIntoFloat) -> f32 {
            self.inner.borrow_mut().advance(dt.into_float() as f32)
        }

        /// advance_by(dt, speed) -> float：本次用指定倍率，不改 speed 字段
        #[pymethod]
        fn advance_by(&self, dt: ArgIntoFloat, speed: ArgIntoFloat) -> f32 {
            self.inner
                .borrow_mut()
                .advance_by(dt.into_float() as f32, speed.into_float() as f32)
        }

        /// time() -> float：当前内部时间（秒，已按 loop/clamp 归一）
        #[pymethod]
        fn time(&self) -> f32 {
            self.inner.borrow().time()
        }

        /// phase() -> float：当前相位
        #[pymethod]
        fn phase(&self) -> f32 {
            self.inner.borrow().phase()
        }

        /// seek(seconds)
        #[pymethod]
        fn seek(&self, seconds: ArgIntoFloat) {
            self.inner.borrow_mut().seek(seconds.into_float() as f32);
        }

        /// seek_phase(phase)
        #[pymethod]
        fn seek_phase(&self, phase: ArgIntoFloat) {
            self.inner
                .borrow_mut()
                .seek_phase(phase.into_float() as f32);
        }

        #[pymethod]
        fn speed(&self) -> f32 {
            self.inner.borrow().speed()
        }

        #[pymethod]
        fn set_speed(&self, speed: ArgIntoFloat) {
            self.inner
                .borrow_mut()
                .set_speed(speed.into_float() as f32);
        }

        /// finished() -> bool：非循环播完为真，循环恒假
        #[pymethod]
        fn finished(&self) -> bool {
            self.inner.borrow().finished()
        }

        /// reset()：回到起点（speed 保留）
        #[pymethod]
        fn reset(&self) {
            self.inner.borrow_mut().reset();
        }
    }

    // ---------- Layer / blend / fold ----------

    /// Layer —— 每帧组装的一层。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "Layer", unhashable = true)]
    pub(crate) struct PyLayer {
        pub(crate) pose: PyRef<PyPose>,
        pub(crate) weight: f32,
        pub(crate) mask: Option<PyRef<PyMask>>,
        pub(crate) mode: ozz::BlendMode,
    }

    impl std::fmt::Debug for PyLayer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Layer(<w={:.3}>)", self.weight)
        }
    }

    impl Constructor for PyLayer {
        type Args = LayerArgs;
        fn py_new(_cls: &Py<PyType>, args: Self::Args, vm: &VirtualMachine) -> PyResult<Self> {
            let mode_s = opt_str(&args.mode, "override", vm)?;
            let mode = parse_mode(&mode_s, vm)?;
            let mask = match &args.mask {
                None => None,
                Some(o) if vm.is_none(o) => None,
                Some(o) => Some(
                    o.clone()
                        .downcast::<PyMask>()
                        .map_err(|_| vm.new_type_error("mask 要 Mask"))?,
                ),
            };
            Ok(PyLayer {
                pose: args.pose,
                weight: args.weight.into_float() as f32,
                mask,
                mode,
            })
        }
    }

    #[pyclass(with(Constructor))]
    impl PyLayer {
        #[pymethod]
        fn weight(&self) -> f32 {
            self.weight
        }

        #[pymethod]
        fn mode(&self, vm: &VirtualMachine) -> PyObjectRef {
            let s = match self.mode {
                ozz::BlendMode::Override => "override",
                ozz::BlendMode::Additive => "additive",
            };
            vm.ctx.new_str(s).into()
        }

        #[pymethod]
        fn has_mask(&self) -> bool {
            self.mask.is_some()
        }
    }

    #[derive(FromArgs)]
    pub(crate) struct LayerArgs {
        pose: PyRef<PyPose>,
        weight: ArgIntoFloat,
        #[pyarg(any, optional)]
        mask: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        mode: Option<PyObjectRef>,
    }

    #[derive(FromArgs)]
    struct BlendArgs {
        base: PyRef<PyPose>,
        pose: PyRef<PyPose>,
        w: ArgIntoFloat,
        rest: PyRef<PyPose>,
        #[pyarg(any, optional)]
        mask: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        mode: Option<PyObjectRef>,
        #[pyarg(any, optional)]
        out: Option<PyObjectRef>,
    }

    /// blend(base, pose, w, rest, mask=None, mode="override", out=None) -> Pose
    #[pyfunction]
    fn blend(args: BlendArgs, vm: &VirtualMachine) -> PyResult<PyRef<PyPose>> {
        let mode_s = opt_str(&args.mode, "override", vm)?;
        let mode = parse_mode(&mode_s, vm)?;
        let mask = match &args.mask {
            None => None,
            Some(o) if vm.is_none(o) => None,
            Some(o) => Some(
                o.clone()
                    .downcast::<PyMask>()
                    .map_err(|_| vm.new_type_error("mask 要 Mask"))?,
            ),
        };
        let result = {
            let base = args.base.inner.borrow();
            let pose = args.pose.inner.borrow();
            let rest = args.rest.inner.borrow();
            ozz::blend(&base, &pose, args.w.into_float() as f32, &rest, mask.as_deref().map(|m| &*m.inner), mode)
                .map_err(|e| arg_err(vm, e))?
        };
        Ok(store_pose(result, args.out, vm)?)
    }

    #[derive(FromArgs)]
    struct FoldArgs {
        layers: PyObjectRef,
        rest: PyRef<PyPose>,
        #[pyarg(any, optional)]
        out: Option<PyObjectRef>,
    }

    /// fold(layers, rest, out=None) -> Pose
    #[pyfunction]
    fn fold(args: FoldArgs, vm: &VirtualMachine) -> PyResult<PyRef<PyPose>> {
        let items: Vec<PyObjectRef> =
            vm.extract_elements_with(&args.layers, |o| Ok(o.to_owned()))?;
        let mut layer_objs: Vec<PyRef<PyLayer>> = Vec::with_capacity(items.len());
        for (i, o) in items.into_iter().enumerate() {
            layer_objs.push(
                o.downcast::<PyLayer>()
                    .map_err(|_| vm.new_type_error(format!("layers[{i}] 要 Layer")))?,
            );
        }
        let pose_refs: Vec<PyRef<PyPose>> = layer_objs.iter().map(|l| l.pose.clone()).collect();
        let mask_arcs: Vec<Option<Arc<ozz::Mask>>> = layer_objs
            .iter()
            .map(|l| l.mask.as_ref().map(|m| m.inner.clone()))
            .collect();

        let result = {
            let rest = args.rest.inner.borrow();
            let guards: Vec<std::cell::Ref<'_, ozz::Pose>> =
                pose_refs.iter().map(|p| p.inner.borrow()).collect();
            let mut layers: Vec<ozz::Layer<'_>> = Vec::with_capacity(layer_objs.len());
            for (i, l) in layer_objs.iter().enumerate() {
                layers.push(ozz::Layer {
                    pose: &guards[i],
                    weight: l.weight,
                    mask: mask_arcs[i].as_deref(),
                    mode: l.mode,
                });
            }
            ozz::fold(&layers, &rest).map_err(|e| arg_err(vm, e))?
        };
        Ok(store_pose(result, args.out, vm)?)
    }

    fn store_pose(
        result: ozz::Pose,
        out: Option<PyObjectRef>,
        vm: &VirtualMachine,
    ) -> PyResult<PyRef<PyPose>> {
        match out {
            None => Ok(PyPose {
                inner: RefCell::new(result),
            }
            .into_ref(&vm.ctx)),
            Some(o) if vm.is_none(&o) => Ok(PyPose {
                inner: RefCell::new(result),
            }
            .into_ref(&vm.ctx)),
            Some(o) => {
                let target = o
                    .downcast::<PyPose>()
                    .map_err(|_| vm.new_type_error("out 要 Pose"))?;
                target.inner.borrow_mut().copy_from(&result).map_err(|e| arg_err(vm, e))?;
                Ok(target)
            }
        }
    }

    // ---------- Transition ----------

    /// TransitionState —— 过渡进度（每次过渡新建）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "TransitionState", unhashable = true)]
    pub(crate) struct PyTransitionState {
        pub(crate) elapsed: RefCell<f32>,
    }

    impl std::fmt::Debug for PyTransitionState {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "TransitionState(<{:.3}s>)", self.elapsed.borrow())
        }
    }

    impl Constructor for PyTransitionState {
        type Args = ();
        fn py_new(_cls: &Py<PyType>, _args: (), _vm: &VirtualMachine) -> PyResult<Self> {
            Ok(PyTransitionState {
                elapsed: RefCell::new(0.0),
            })
        }
    }

    #[pyclass(with(Constructor))]
    impl PyTransitionState {
        #[pymethod]
        fn elapsed(&self) -> f32 {
            *self.elapsed.borrow()
        }

        #[pymethod]
        fn set_elapsed(&self, v: ArgIntoFloat) {
            *self.elapsed.borrow_mut() = v.into_float() as f32;
        }
    }

    /// Transition —— 权重包络计算器。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "Transition", unhashable = true)]
    pub(crate) struct PyTransition {
        pub(crate) inner: ozz::Transition,
    }

    impl std::fmt::Debug for PyTransition {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "Transition(<{:.3}s>)", self.inner.duration())
        }
    }

    impl Constructor for PyTransition {
        type Args = TransitionArgs;
        fn py_new(_cls: &Py<PyType>, args: Self::Args, vm: &VirtualMachine) -> PyResult<Self> {
            let curve = match opt_str(&args.curve, "smoothstep", vm)?.as_str() {
                "linear" => ozz::Curve::Linear,
                "smoothstep" => ozz::Curve::Smoothstep,
                other => {
                    return Err(vm.new_value_error(format!(
                        "curve 只能是 \"linear\" / \"smoothstep\"，收到 {other:?}"
                    )))
                }
            };
            Ok(PyTransition {
                inner: ozz::Transition::new(args.duration.into_float() as f32, curve),
            })
        }
    }

    #[derive(FromArgs)]
    pub(crate) struct TransitionArgs {
        duration: ArgIntoFloat,
        #[pyarg(any, optional)]
        curve: Option<PyObjectRef>,
    }

    #[pyclass(with(Constructor))]
    impl PyTransition {
        #[pymethod]
        fn duration(&self) -> f32 {
            self.inner.duration()
        }

        /// step(elapsed) -> float
        #[pymethod]
        fn step(&self, elapsed: ArgIntoFloat) -> f32 {
            self.inner.step(elapsed.into_float() as f32)
        }

        /// elapsed_for(weight) -> float：权重反解时间，用于打断/反向接续
        #[pymethod]
        fn elapsed_for(&self, weight: ArgIntoFloat) -> f32 {
            self.inner.elapsed_for(weight.into_float() as f32)
        }

        /// advance(state, dt) -> float：推进状态并出权重
        #[pymethod]
        fn advance(&self, state: PyRef<PyTransitionState>, dt: ArgIntoFloat) -> f32 {
            let d = dt.into_float() as f32;
            let w = self.inner.step(*state.elapsed.borrow() + d);
            *state.elapsed.borrow_mut() += d;
            w
        }
    }

    // ---------- MotionExtractor ----------

    /// MotionDelta —— 一帧根运动增量。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "MotionDelta", unhashable = true)]
    pub(crate) struct PyMotionDelta {
        pub(crate) inner: ozz::MotionDelta,
    }

    impl std::fmt::Debug for PyMotionDelta {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "MotionDelta({:?})", self.inner.translation)
        }
    }

    #[pyclass]
    impl PyMotionDelta {
        #[pymethod]
        fn translation(&self, vm: &VirtualMachine) -> PyObjectRef {
            vm.new_tuple((
                self.inner.translation[0] as f64,
                self.inner.translation[1] as f64,
                self.inner.translation[2] as f64,
            ))
            .into()
        }

        #[pymethod]
        fn rotation(&self, vm: &VirtualMachine) -> PyObjectRef {
            vm.new_tuple((
                self.inner.rotation[0] as f64,
                self.inner.rotation[1] as f64,
                self.inner.rotation[2] as f64,
                self.inner.rotation[3] as f64,
            ))
            .into()
        }

        #[pymethod]
        fn velocity(&self, vm: &VirtualMachine) -> PyObjectRef {
            vm.new_tuple((
                self.inner.velocity[0] as f64,
                self.inner.velocity[1] as f64,
                self.inner.velocity[2] as f64,
            ))
            .into()
        }
    }

    /// MotionExtractor —— 有状态根运动提取。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "MotionExtractor", unhashable = true)]
    pub(crate) struct PyMotionExtractor {
        pub(crate) inner: RefCell<ozz::MotionExtractor>,
    }

    impl std::fmt::Debug for PyMotionExtractor {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "MotionExtractor(<root {}>)", self.inner.borrow().root_joint())
        }
    }

    impl Constructor for PyMotionExtractor {
        type Args = MotionArgs;
        fn py_new(_cls: &Py<PyType>, args: Self::Args, vm: &VirtualMachine) -> PyResult<Self> {
            let root = opt_usize(&args.root_joint, 0, vm)?;
            Ok(PyMotionExtractor {
                inner: RefCell::new(ozz::MotionExtractor::new(root)),
            })
        }
    }

    #[derive(FromArgs)]
    pub(crate) struct MotionArgs {
        #[pyarg(any, optional)]
        root_joint: Option<PyObjectRef>,
    }

    #[pyclass(with(Constructor))]
    impl PyMotionExtractor {
        /// extract(pose, dt) -> (Pose, MotionDelta)
        #[pymethod]
        fn extract(
            &self,
            pose: PyRef<PyPose>,
            dt: ArgIntoFloat,
            vm: &VirtualMachine,
        ) -> PyResult<PyObjectRef> {
            let (out, delta) = self
                .inner
                .borrow_mut()
                .extract(&pose.inner.borrow(), dt.into_float() as f32)
                .map_err(|e| arg_err(vm, e))?;
            let p = PyPose {
                inner: RefCell::new(out),
            }
            .into_ref(&vm.ctx);
            let d = PyMotionDelta { inner: delta }.into_ref(&vm.ctx);
            Ok(vm.new_tuple((p, d)).into())
        }

        /// reset()：丢掉上一帧根（切动画 / 瞬移后必须调）
        #[pymethod]
        fn reset(&self) {
            self.inner.borrow_mut().reset();
        }
    }

    // ---------- 资产构造器（保留：把 glTF 骨架/动画写成 ozz 字节） ----------

    fn vec3(obj: PyObjectRef, what: &str, vm: &VirtualMachine) -> PyResult<[f32; 3]> {
        let v = floats(obj, vm)?;
        if v.len() != 3 {
            return Err(vm.new_value_error(format!("{what} 要 3 个数，收到 {}", v.len())));
        }
        Ok([v[0], v[1], v[2]])
    }

    fn vec4(obj: PyObjectRef, what: &str, vm: &VirtualMachine) -> PyResult<[f32; 4]> {
        let v = floats(obj, vm)?;
        if v.len() != 4 {
            return Err(vm.new_value_error(format!("{what} 要 4 个数，收到 {}", v.len())));
        }
        Ok([v[0], v[1], v[2], v[3]])
    }

    fn bone_joints(bones: PyObjectRef, vm: &VirtualMachine) -> PyResult<Vec<::pygame_ozz::build::Joint>> {
        let items: Vec<PyObjectRef> = vm.extract_elements_with(&bones, |o| Ok(o.to_owned()))?;
        let mut out = Vec::with_capacity(items.len());
        for (idx, b) in items.iter().enumerate() {
            let get = |k: &str| -> PyResult<PyObjectRef> {
                b.get_item(k, vm).map_err(|_| {
                    vm.new_value_error(format!("bones[{idx}] 缺字段 '{k}'（要 name/parent/t/r/s）"))
                })
            };
            let name = get("name")?
                .str(vm)
                .map(|s| s.to_string())
                .unwrap_or_default();
            let p = i64::try_from_object(vm, get("parent")?)
                .map_err(|_| vm.new_value_error(format!("bones[{idx}].parent 要整数")))?;
            if p >= out.len() as i64 {
                return Err(vm.new_value_error(format!(
                    "bones[{idx}].parent={p} 不在已有关节 0..{} 之内（父必须在子之前）",
                    out.len()
                )));
            }
            out.push(::pygame_ozz::build::Joint {
                name,
                parent: if p < 0 { None } else { Some(p as usize) },
                translation: vec3(get("t")?, "t", vm)?,
                rotation: vec4(get("r")?, "r", vm)?,
                scale: vec3(get("s")?, "s", vm)?,
            });
        }
        Ok(out)
    }

    /// SkeletonBuilder —— 逐关节攒骨架，to_bytes() 出 .ozz 字节。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "SkeletonBuilder", unhashable = true)]
    pub(crate) struct PySkeletonBuilder {
        joints: RefCell<Vec<::pygame_ozz::build::Joint>>,
    }

    impl std::fmt::Debug for PySkeletonBuilder {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(f, "SkeletonBuilder(<{} joints>)", self.joints.borrow().len())
        }
    }

    impl Constructor for PySkeletonBuilder {
        type Args = ();
        fn py_new(_cls: &Py<PyType>, _args: (), _vm: &VirtualMachine) -> PyResult<Self> {
            Ok(Self {
                joints: RefCell::new(Vec::new()),
            })
        }
    }

    #[pyclass(with(Constructor))]
    impl PySkeletonBuilder {
        /// add_joint(name, parent, translation, rotation, scale)
        #[pymethod]
        fn add_joint(
            &self,
            name: PyStrRef,
            parent: PyObjectRef,
            translation: PyObjectRef,
            rotation: PyObjectRef,
            scale: PyObjectRef,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            let p = i64::try_from_object(vm, parent)?;
            let n = self.joints.borrow().len();
            if p >= n as i64 {
                return Err(vm.new_value_error(format!(
                    "父索引 {p} 不在已有关节 0..{n} 之内（父必须在子之前）"
                )));
            }
            self.joints.borrow_mut().push(::pygame_ozz::build::Joint {
                name: name.to_str().unwrap_or("").to_owned(),
                parent: if p < 0 { None } else { Some(p as usize) },
                translation: vec3(translation, "translation", vm)?,
                rotation: vec4(rotation, "rotation", vm)?,
                scale: vec3(scale, "scale", vm)?,
            });
            Ok(())
        }

        /// add_bones(bones)：一次把 modelparse 的 mesh()["bones"] 整批转成关节
        #[pymethod]
        fn add_bones(&self, bones: PyObjectRef, vm: &VirtualMachine) -> PyResult<()> {
            let add = bone_joints(bones, vm)?;
            self.joints.borrow_mut().extend(add);
            Ok(())
        }

        #[pymethod]
        fn count(&self) -> usize {
            self.joints.borrow().len()
        }

        #[pymethod]
        fn to_bytes(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let data = ::pygame_ozz::build::skeleton_bytes(&self.joints.borrow())
                .ok_or_else(|| vm.new_value_error("骨架写不出：空骨架 / 父索引越界 / 关节过多"))?;
            Ok(vm.ctx.new_bytes(data).into())
        }
    }

    /// AnimationBuilder —— 逐帧攒动画，to_bytes() 出 .ozz 字节。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "AnimationBuilder", unhashable = true)]
    pub(crate) struct PyAnimationBuilder {
        name: String,
        times: RefCell<Vec<f32>>,
        frames: RefCell<Vec<Vec<[f32; 10]>>>,
        joints: RefCell<Option<usize>>,
    }

    impl std::fmt::Debug for PyAnimationBuilder {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            write!(
                f,
                "AnimationBuilder(<{} frames x {} joints>)",
                self.times.borrow().len(),
                self.joints.borrow().unwrap_or(0)
            )
        }
    }

    #[derive(FromArgs)]
    pub(crate) struct AnimArgs {
        #[pyarg(any, optional)]
        name: Option<PyStrRef>,
    }

    impl Constructor for PyAnimationBuilder {
        type Args = AnimArgs;
        fn py_new(_cls: &Py<PyType>, args: Self::Args, _vm: &VirtualMachine) -> PyResult<Self> {
            Ok(Self {
                name: args
                    .name
                    .and_then(|n| n.to_str().map(str::to_owned))
                    .unwrap_or_default(),
                times: RefCell::new(Vec::new()),
                frames: RefCell::new(Vec::new()),
                joints: RefCell::new(None),
            })
        }
    }

    #[pyclass(with(Constructor))]
    impl PyAnimationBuilder {
        fn push_frame(&self, t: f32, v: Vec<f32>) -> Result<(), String> {
            if v.len() % 10 != 0 || v.is_empty() {
                return Err(format!(
                    "locals 长度要 10 的倍数（每关节 10 个数），收到 {}",
                    v.len()
                ));
            }
            let n = v.len() / 10;
            let cur = *self.joints.borrow();
            match cur {
                Some(k) if k != n => {
                    return Err(format!("关节数不一致：前面 {}、这次 {n}", k));
                }
                _ => *self.joints.borrow_mut() = Some(n),
            }
            self.times.borrow_mut().push(t);
            self.frames.borrow_mut().push(
                v.chunks_exact(10)
                    .map(|c| {
                        let mut a = [0.0f32; 10];
                        a.copy_from_slice(c);
                        a
                    })
                    .collect(),
            );
            Ok(())
        }

        /// add_frame(time, locals)
        #[pymethod]
        fn add_frame(&self, time: ArgIntoFloat, locals: PyObjectRef, vm: &VirtualMachine) -> PyResult<()> {
            let t = time.into_float() as f32;
            self.push_frame(t, floats(locals, vm)?)
                .map_err(|e| vm.new_value_error(e))
        }

        /// add_baked(baked)
        #[pymethod]
        fn add_baked(&self, baked: PyObjectRef, vm: &VirtualMachine) -> PyResult<()> {
            let times = floats(
                baked
                    .get_item("times", vm)
                    .map_err(|_| vm.new_value_error("baked 缺 'times'（要 bake() 的返回）"))?,
                vm,
            )?;
            let locals = floats(
                baked
                    .get_item("locals", vm)
                    .map_err(|_| vm.new_value_error("baked 缺 'locals'（要 bake() 的返回）"))?,
                vm,
            )?;
            if times.is_empty() {
                return Err(vm.new_value_error("baked 没有帧（times 为空）"));
            }
            let stride = times.len() * 10;
            if locals.is_empty() || locals.len() % stride != 0 {
                return Err(vm.new_value_error(format!(
                    "locals 长度 {} 与帧数 {} 对不上（每帧应是 10×关节数）",
                    locals.len(),
                    times.len()
                )));
            }
            let per_frame = locals.len() / times.len();
            for (i, t) in times.iter().enumerate() {
                let seg = locals[i * per_frame..(i + 1) * per_frame].to_vec();
                self.push_frame(*t, seg).map_err(|e| vm.new_value_error(e))?;
            }
            Ok(())
        }

        #[pymethod]
        fn count(&self) -> usize {
            self.times.borrow().len()
        }

        #[pymethod]
        fn duration(&self) -> f32 {
            self.times.borrow().last().copied().unwrap_or(0.0)
        }

        #[pymethod]
        fn to_bytes(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let times = self.times.borrow();
            let frames = self.frames.borrow();
            let data = ::pygame_ozz::build::animation_bytes(&self.name, &times, &frames)
                .ok_or_else(|| vm.new_value_error("动画写不出：帧数 < 2 / 时间非递增 / 关节数为 0"))?;
            Ok(vm.ctx.new_bytes(data).into())
        }
    }

    // ---------- demo 资产 ----------

    /// demo_skeleton() -> Skeleton：内嵌 ozz playback 测试骨架
    #[pyfunction]
    fn demo_skeleton(vm: &VirtualMachine) -> PyResult<PyRef<PySkeleton>> {
        match ozz::Skeleton::from_bytes(ozz::demo_skeleton_bytes()) {
            Ok(s) => Ok(PySkeleton { inner: Arc::new(s) }.into_ref(&vm.ctx)),
            Err(e) => Err(arg_err(vm, e)),
        }
    }

    /// demo_clip(loop=True) -> Clip：内嵌 ozz playback 测试动画
    #[pyfunction]
    fn demo_clip(vm: &VirtualMachine) -> PyResult<PyRef<PyClip>> {
        let skel = match ozz::Skeleton::from_bytes(ozz::demo_skeleton_bytes()) {
            Ok(s) => s,
            Err(e) => return Err(arg_err(vm, e)),
        };
        match ozz::Clip::from_bytes(ozz::demo_animation_bytes(), &skel, true) {
            Ok(c) => Ok(PyClip {
                inner: RefCell::new(c),
            }
            .into_ref(&vm.ctx)),
            Err(e) => Err(arg_err(vm, e)),
        }
    }
}

pub(crate) use self::pygame_ozz::module_def;
