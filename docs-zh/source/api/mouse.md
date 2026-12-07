# pygame.mouse

鼠标模块——查询光标位置与按键状态、控制光标可见性、锁定光标。

位置坐标为**逻辑中心系**：原点在屏幕中心、y 轴向上。与 `pygame.event`
配对使用：事件负责推送（MOUSEMOTION / MOUSEBUTTONDOWN），这里负责查询
即时状态。

## 函数

### get_pos() -> (x, y)

返回光标当前位置 `(x, y)`。事件泵启动前为 `(0, 0)`。

```python
x, y = pygame.mouse.get_pos()
```

### get_pressed() -> (left, middle, right)

返回左、中、右三键的按下状态。

```python
left, middle, right = pygame.mouse.get_pressed()
if left:
    shoot()
```

### get_rel() -> (dx, dy)

返回自上次调用本函数以来的光标位移，连续调用时逐段累加。取值来源
随模式不同：

- **绝对模式**（默认）：光标位置差分。光标撞到窗口边缘后位移按 0
  计——转到边界就停。
- **相对模式**（`set_relative(True)`）：硬件原始增量累加，不受窗口
  边界限制，可以无限旋转；不满 1 像素的余量留到下次，慢速移动不会
  被截成 0。

统一为**逻辑中心系**（y 向上）：鼠标下移时 `dy` 为负。

```python
dx, dy = pygame.mouse.get_rel()
yaw += dx * 0.3
pitch += dy * 0.3
```

### set_visible(visible)

设置光标是否可见。

```python
pygame.mouse.set_visible(False)   # 隐藏光标
```

### get_visible() -> bool

返回光标当前是否可见。

### set_grab(grabbed)

锁定光标到窗口客户区内——光标无法移出窗口，配合
`set_visible(False)` 实现 FPS 类游戏的沉浸式鼠标控制。

```python
pygame.mouse.set_grab(True)        # 锁定
pygame.mouse.set_visible(False)    # 隐藏光标
# ...游戏进行中...
pygame.mouse.set_grab(False)       # 释放
pygame.mouse.set_visible(True)
```

### get_grab() -> bool

返回光标当前是否被锁定。

### set_relative(enable) -> bool

开 / 关**相对鼠标模式**——FPS 视角的正确做法。

开启后光标被锁定并隐藏，`get_rel()` 改为返回硬件增量：鼠标怎么甩都
不会撞到窗口边界，水平能转 360° 乃至无限圈。`set_grab` 只能把光标关
在窗口里，转到边界就停；要无限转向得用本函数。

```python
if not pygame.mouse.set_relative(True):
    print("这台机器 / 这个浏览器不支持相对模式")
    return

yaw = 0.0
pitch = 0.0
while running:
    dx, dy = pygame.mouse.get_rel()
    yaw += dx * 0.15                                   # 不 wrap，可累加到几千度
    pitch = max(-89.0, min(89.0, pitch + dy * 0.15))   # y 向上，下移 dy 为负
    ...
pygame.mouse.set_relative(False)                       # 退出时恢复
```

各端实现：Windows 用 Raw Input（`WM_INPUT`）、macOS 用
`CGGetLastMouseDelta`、Wayland 用 `zwp_pointer_constraints_v1` 锁定 +
`zwp_relative_pointer_v1` 的**未加速**增量、浏览器用 Pointer Lock。

返回底层是否**真的**进入了相对模式：合成器不支持 pointer-constraints、
浏览器拒绝 Pointer Lock（常见于不在用户手势里调用）时返回 `False`，
此时 `get_rel()` 仍是位置差分。

### is_relative() -> bool

返回相对模式是否**实际生效**——与 `set_relative` 的返回值同源，不会
出现"请求了但没开"的假阳性。

### get_focused() -> bool

返回窗口是否拥有鼠标聚焦。

### set_pos(pos)

将光标状态表更新到指定位置。注意：仅更新内部状态表，不移动真实
光标、也不产生合成移动事件。

```python
pygame.mouse.set_pos((400, 300))
```
