//! pygame_ozz —— 3D 骨骼动画绑定（阶段 4；独立顶层 Python 模块
//! ——pygame_spine 同范式：`import pygame_ozz` 直达）。
//!
//! 上游 = ozz-animation-rs（MPL-2.0，ozz-animation 的 Rust 移植——
//! 确定性采样 / 混合 / IK / 蒙皮 job 管线），经 pygame_ozz 兄弟 crate
//! 的 Player 会话（采样→局部→模型矩阵三段 job 薄封装）。
//!
//! ⚠️ 工具链：上游使用 std::simd——**需 nightly rustc 构建**。feature
//! `ozz` 门控（不在 default——stable 默认构建不含本模块，import 即
//! AttributeError）；nightly 宿主构建激活
//! （`cargo +nightly build --features ozz`）。
//!
//! 数据流：`demo_player()` / `Player(skeleton_bytes, animation_bytes)`
//! → `sample(ratio)` → `model_matrices()`（每关节 16 f32 列主矩阵流
//! ——引擎蒙皮 mesh draw 面落地后接 GPU；v1 数据出口）。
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
    use rustpython_vm::builtins::{PyBytesRef, PyStrRef};
    use rustpython_vm::TryFromObject;
    use ::pygame_ozz::build;
    use std::cell::RefCell;

    // 内层模块与 crate 同名——`::` 全路径别名（pygame_spine 同款）
    use crate::rpy::pygame::render::render::{ArrayDtype, PyArray};
    use ::pygame_ozz as ozz;

    /// OzzPlayer（采样→模型矩阵会话——sample 就地缓存，model_matrices
    /// 读缓存；nightly 构建专属）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "OzzPlayer", unhashable = true)]
    pub(crate) struct PyOzzPlayer {
        pub(crate) inner: RefCell<ozz::Player>,
    }

    impl std::fmt::Debug for PyOzzPlayer {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&format!(
                "OzzPlayer(<{} joints>)",
                self.inner.borrow().num_joints()
            ))
        }
    }

    /// 构造收参（双 .ozz 路径——skeleton.ozz + animation.ozz；路径进
    /// 对象出，io 在绑定层闭环——Python 零搬运）。
    #[derive(FromArgs)]
    pub(crate) struct PlayerArgs {
        /// skeleton.ozz 路径
        skeleton_path: String,
        /// animation.ozz 路径
        animation_path: String,
    }

    impl Constructor for PyOzzPlayer {
        type Args = PlayerArgs;

        fn py_new(
            _cls: &Py<PyType>,
            args: Self::Args,
            vm: &VirtualMachine,
        ) -> PyResult<Self> {
            let skel_bytes = starfish_pygame::sfx::read_block(&args.skeleton_path).map_err(|e| format!("io: {e}"))
                .map_err(|e| vm.new_value_error(format!("skeleton.ozz 读取失败: {e}")))?;
            let anim_bytes = starfish_pygame::sfx::read_block(&args.animation_path).map_err(|e| format!("io: {e}"))
                .map_err(|e| vm.new_value_error(format!("animation.ozz 读取失败: {e}")))?;
            match ozz::Player::new(&skel_bytes, &anim_bytes) {
                Ok(p) => Ok(Self {
                    inner: RefCell::new(p),
                }),
                Err(e) => Err(vm.new_value_error(format!("ozz 资产加载失败: {e:?}"))),
            }
        }
    }

    #[pyclass(with(Constructor))]
    impl PyOzzPlayer {
        /// num_joints() -> int：关节数。
        #[pymethod]
        fn num_joints(&self) -> usize {
            self.inner.borrow().num_joints()
        }

        /// joint_names() -> list[str]：关节名表（骨序）。
        #[pymethod]
        fn joint_names(&self, vm: &VirtualMachine) -> PyObjectRef {
            let items: Vec<PyObjectRef> = self
                .inner
                .borrow()
                .joint_names()
                .into_iter()
                .map(|s| vm.ctx.new_str(s).into())
                .collect();
            PyObjectRef::from(vm.ctx.new_list(items))
        }

        /// duration() -> float：动画时长（秒）。
        #[pymethod]
        fn duration(&self) -> f32 {
            self.inner.borrow().duration()
        }

        /// sample(ratio)：采样（0..1 归一动画时间）→ 模型矩阵重建。
        #[pymethod]
        fn sample(&self, ratio: ArgIntoFloat, vm: &VirtualMachine) -> PyResult<()> {
            self.inner
                .borrow_mut()
                .sample(ratio.into_float() as f32)
                .map_err(|e| vm.new_value_error(format!("采样失败: {e:?}")))
        }

        /// model_matrices() -> Array[f32]：模型矩阵流（每关节 16 f32
        /// 列主——蒙皮 mesh draw 面的消费形态；v1 数据出口）。骨数定长
        /// 的那一份用 model_matrices_padded()。
        #[pymethod]
        fn model_matrices(&self, vm: &VirtualMachine) -> PyObjectRef {
            let vals = self.inner.borrow().model_matrices();
            PyArray::from_f32(vm, &vals)
        }

        /// model_matrices_padded(max_bones) -> Array[f32]：定长版——
        /// 同 model_matrices，但补齐到 max_bones 个（空槽是单位阵）。
        /// shader 的骨骼数组是定长的，这里一次给够，调用方不用再拼；
        /// 骨数超过 max_bones 报错（截断 = 静默错画面）。
        #[pymethod]
        fn model_matrices_padded(
            &self,
            max_bones: PyObjectRef,
            vm: &VirtualMachine,
        ) -> PyResult<PyObjectRef> {
            use rustpython_vm::TryFromObject;
            let max = usize::try_from_object(vm, max_bones)
                .map_err(|_| vm.new_type_error("max_bones 要整数"))?;
            let vals = self
                .inner
                .borrow()
                .model_matrices_padded(max)
                .map_err(|e| vm.new_value_error(e))?;
            Ok(PyArray::from_f32(vm, &vals))
        }

        /// joint_positions_xy() -> Array[f32]：关节世界位（**平铺 x,y**，
        /// 2×关节数 个数；上一次 sample 的缓存）——自绘/投影的消费形态。
        /// 只算包围盒请用 joint_bounds_xy()，别把坐标搬出来再求 min/max。
        #[pymethod]
        fn joint_positions_xy(&self, vm: &VirtualMachine) -> PyObjectRef {
            let pos = self.inner.borrow().joint_positions_xy();
            let mut flat: Vec<f32> = Vec::with_capacity(pos.len() * 2);
            for (x, y) in pos {
                flat.push(x);
                flat.push(y);
            }
            PyArray::from_f32(vm, &flat)
        }

        /// joint_bounds_xy() -> tuple[float, float, float, float] | None：
        /// 关节 xy 包围盒 (minx, miny, maxx, maxy)——自适应缩放的调用方
        /// 只要这 4 个数。未 sample 时各骨都在原点，给 (0,0,0,0)，
        /// 所以请在 sample() 之后取。
        #[pymethod]
        fn joint_bounds_xy(&self, vm: &VirtualMachine) -> PyObjectRef {
            match self.inner.borrow().joint_bounds_xy() {
                Some((x0, y0, x1, y1)) => vm
                    .new_tuple((x0 as f64, y0 as f64, x1 as f64, y1 as f64))
                    .into(),
                None => vm.ctx.none(),
            }
        }

        /// joint_parents() -> list[int]：父关节索引表（骨序；根 = -1）。
        #[pymethod]
        fn joint_parents(&self, vm: &VirtualMachine) -> PyObjectRef {
            let items: Vec<PyObjectRef> = self
                .inner
                .borrow()
                .joint_parents()
                .into_iter()
                .map(|p| vm.ctx.new_int(p as i64).into())
                .collect();
            PyObjectRef::from(vm.ctx.new_list(items))
        }
    }

    /// demo_player() -> OzzPlayer：playback 测试资产直构（零资产测试
    /// 链——绑定/测试即装即跑）。
    #[pyfunction]
    fn demo_player(vm: &VirtualMachine) -> PyResult<PyRef<PyOzzPlayer>> {
        match ozz::Player::new(ozz::demo_skeleton_bytes(), ozz::demo_animation_bytes()) {
            Ok(p) => Ok(PyOzzPlayer {
                inner: RefCell::new(p),
            }
            .into_ref(&vm.ctx)),
            Err(e) => Err(vm.new_value_error(format!("ozz demo 资产加载失败: {e:?}"))),
        }
    }

    /// player_from_bytes(skeleton_bytes, animation_bytes) -> OzzPlayer：
    /// 内存字节直构——配合 SkeletonBuilder / AnimationBuilder，把任意
    /// 来源（glTF 的 rig、DCC 导出的骨架）烘成 ozz 资产后当场跑。
    #[pyfunction]
    fn player_from_bytes(
        skeleton_bytes: PyBytesRef,
        animation_bytes: PyBytesRef,
        vm: &VirtualMachine,
    ) -> PyResult<PyRef<PyOzzPlayer>> {
        match ozz::Player::new(skeleton_bytes.as_bytes(), animation_bytes.as_bytes()) {
            Ok(p) => Ok(PyOzzPlayer {
                inner: RefCell::new(p),
            }
            .into_ref(&vm.ctx)),
            Err(e) => Err(vm.new_value_error(format!("ozz 资产加载失败: {e:?}"))),
        }
    }

    fn floats(obj: PyObjectRef, vm: &VirtualMachine) -> PyResult<Vec<f32>> {
        // Array 直读（bake() 的 times/locals 就是 Array，不逐元素进 py 堆）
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

    /// SkeletonBuilder —— 逐关节攒骨架，to_bytes() 出 .ozz 字节。
    /// 关节必须父在子前（父索引 < 自己）。
    #[derive(PyPayload)]
    #[pyattr]
    #[pyclass(module = "pygame_ozz", name = "SkeletonBuilder", unhashable = true)]
    pub(crate) struct PySkeletonBuilder {
        joints: RefCell<Vec<build::Joint>>,
    }

    impl std::fmt::Debug for PySkeletonBuilder {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str(&format!("SkeletonBuilder(<{} joints>)", self.joints.borrow().len()))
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
        /// add_joint(name, parent, translation, rotation, scale)：parent
        /// 传 -1 表示根；rotation 是 [x, y, z, w] 单位四元数，scale 常传
        /// [1,1,1]。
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
            self.joints.borrow_mut().push(build::Joint {
                name: name.to_str().unwrap_or("").to_owned(),
                parent: if p < 0 { None } else { Some(p as usize) },
                translation: vec3(translation, "translation", vm)?,
                rotation: vec4(rotation, "rotation", vm)?,
                scale: vec3(scale, "scale", vm)?,
            });
            Ok(())
        }

        /// add_bones(bones)：一次把 modelparse 的 `mesh()["bones"]` 整批
        /// 转成关节——等价于对每一项调 add_joint，但不用在 Python 里写循环。
        /// 每项要 name / parent / t / r / s（父仍必须排在子前面）。
        #[pymethod]
        fn add_bones(&self, bones: PyObjectRef, vm: &VirtualMachine) -> PyResult<()> {
            let items: Vec<PyObjectRef> =
                vm.extract_elements_with(&bones, |o| Ok(o.to_owned()))?;
            let mut js = self.joints.borrow_mut();
            for (idx, b) in items.iter().enumerate() {
                let get = |k: &str| -> PyResult<PyObjectRef> {
                    b.get_item(k, vm).map_err(|_| {
                        vm.new_value_error(format!(
                            "bones[{idx}] 缺字段 '{k}'（要 name/parent/t/r/s）"
                        ))
                    })
                };
                let name = get("name")?
                    .str(vm)
                    .map(|s| s.to_string())
                    .unwrap_or_default();
                let p = i64::try_from_object(vm, get("parent")?)
                    .map_err(|_| vm.new_value_error(format!("bones[{idx}].parent 要整数")))?;
                let n = js.len();
                if p >= n as i64 {
                    return Err(vm.new_value_error(format!(
                        "bones[{idx}].parent={p} 不在已有关节 0..{n} 之内（父必须在子之前）"
                    )));
                }
                js.push(build::Joint {
                    name,
                    parent: if p < 0 { None } else { Some(p as usize) },
                    translation: vec3(get("t")?, "t", vm)?,
                    rotation: vec4(get("r")?, "r", vm)?,
                    scale: vec3(get("s")?, "s", vm)?,
                });
            }
            Ok(())
        }

        /// count() -> int：已添加关节数。
        #[pymethod]
        fn count(&self) -> usize {
            self.joints.borrow().len()
        }

        /// to_bytes() -> bytes：骨架资产（可以直接 player_from_bytes）。
        #[pymethod]
        fn to_bytes(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let data = build::skeleton_bytes(&self.joints.borrow())
                .ok_or_else(|| vm.new_value_error("骨架写不出：空骨架 / 父索引越界 / 关节过多"))?;
            Ok(vm.ctx.new_bytes(data).into())
        }
    }

    /// AnimationBuilder —— 逐帧攒动画（每帧一份全关节局部变换），
    /// to_bytes() 出 .ozz 字节。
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
            f.write_str(&format!(
                "AnimationBuilder(<{} frames x {} joints>)",
                self.times.borrow().len(),
                self.joints.borrow().unwrap_or(0)
            ))
        }
    }

    #[derive(rustpython_derive::FromArgs)]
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
        /// 一帧入账：校验关节数一致后追加（add_frame / add_baked 共用）。
        fn push_frame(&self, t: f32, v: Vec<f32>) -> Result<(), String> {
            if v.len() % 10 != 0 || v.is_empty() {
                return Err(format!(
                    "locals 长度要 10 的倍数（每关节 10 个数），收到 {}",
                    v.len()
                ));
            }
            let n = v.len() / 10;
            let cur = *self.joints.borrow(); // 借用先结束，下面再取 mut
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

        /// add_frame(time, locals)：time 是秒（单调递增），locals 是
        /// **平铺**的每关节 10 个数 [tx,ty,tz, rx,ry,rz,rw, sx,sy,sz]，
        /// 关节顺序必须与骨架一致。
        #[pymethod]
        fn add_frame(
            &self,
            time: ArgIntoFloat,
            locals: PyObjectRef,
            vm: &VirtualMachine,
        ) -> PyResult<()> {
            let t = time.into_float() as f32;
            self.push_frame(t, floats(locals, vm)?)
                .map_err(|e| vm.new_value_error(e))
        }

        /// add_baked(baked)：一次把 modelparse 的 `bake()` 结果整批加进来
        /// （times + locals 平铺，等价于逐帧 add_frame），不用在 Python 里
        /// 按帧切片。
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
                self.push_frame(*t, seg)
                    .map_err(|e| vm.new_value_error(e))?;
            }
            Ok(())
        }

        /// count() -> int：已加帧数。
        #[pymethod]
        fn count(&self) -> usize {
            self.times.borrow().len()
        }

        /// duration() -> float：最后一帧时间（秒）。
        #[pymethod]
        fn duration(&self) -> f32 {
            self.times.borrow().last().copied().unwrap_or(0.0)
        }

        /// to_bytes() -> bytes：动画资产（可以直接 player_from_bytes）。
        #[pymethod]
        fn to_bytes(&self, vm: &VirtualMachine) -> PyResult<PyObjectRef> {
            let times = self.times.borrow();
            let frames = self.frames.borrow();
            let data = build::animation_bytes(&self.name, &times, &frames).ok_or_else(|| {
                vm.new_value_error("动画写不出：帧数 < 2 / 时间非递增 / 关节数为 0")
            })?;
            Ok(vm.ctx.new_bytes(data).into())
        }
    }
}

pub(crate) use self::pygame_ozz::module_def;
