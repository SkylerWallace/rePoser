use iced::{
    Event,
    event::Status,
    keyboard::{
        Event as KeyEvent,
        key::{Code, Physical},
    },
    window,
};

#[derive(Debug, Clone, Copy)]
pub enum Input {
    Key(Code, bool),
    ReleaseKeys,
    Cancel,
}

pub fn event(event: Event, status: Status, _: window::Id) -> Option<super::Message> {
    let input = match event {
        Event::Window(window::Event::Unfocused) => Input::ReleaseKeys,
        Event::Keyboard(KeyEvent::KeyReleased {
            physical_key: Physical::Code(code),
            ..
        }) => Input::Key(code, false),
        Event::Keyboard(KeyEvent::KeyPressed {
            physical_key: Physical::Code(code),
            modifiers,
            repeat: false,
            ..
        }) if status == Status::Ignored && !modifiers.alt() && !modifiers.logo() => {
            if code == Code::Escape {
                Input::Cancel
            } else {
                Input::Key(code, true)
            }
        }
        _ => return None,
    };
    if let Input::Key(code, _) = input {
        binding(code)?;
    }
    Some(super::Message::CameraInput(input))
}

/// A mouse resting mid-drag sends no events, so ask Windows for the button.
/// Either one counts because the primary button can be swapped.
pub fn pointer_held() -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_RBUTTON,
    };
    [VK_LBUTTON, VK_RBUTTON]
        .into_iter()
        .any(|key| unsafe { GetAsyncKeyState(key as i32) } < 0)
}

pub fn binding(code: Code) -> Option<(usize, i32, u16)> {
    let (axis, step, bit) = match code {
        Code::KeyJ => (0, -2, 0),
        Code::KeyL => (0, 2, 1),
        Code::KeyA => (1, -4, 2),
        Code::KeyD => (1, 4, 3),
        Code::KeyW => (2, -4, 4),
        Code::KeyS => (2, 4, 5),
        Code::ControlLeft => (3, -4, 6),
        Code::Space => (3, 4, 7),
        Code::ControlRight => (3, -4, 12),
        Code::KeyK => (4, -1, 8),
        Code::KeyI => (4, 1, 9),
        Code::KeyQ => (5, -2, 10),
        Code::KeyE => (5, 2, 11),
        _ => return None,
    };
    Some((axis, step, 1 << bit))
}

pub fn movement(held: u16) -> [i32; 6] {
    let mut steps = [0; 6];
    for code in [
        Code::KeyJ,
        Code::KeyL,
        Code::KeyA,
        Code::KeyD,
        Code::KeyW,
        Code::KeyS,
        Code::ControlLeft,
        Code::ControlRight,
        Code::Space,
        Code::KeyK,
        Code::KeyI,
        Code::KeyQ,
        Code::KeyE,
    ] {
        if let Some((axis, step, bit)) = binding(code)
            && held & bit != 0
        {
            steps[axis] += step;
        }
    }
    steps
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn camera_keys_combine_and_cancel_opposites() {
        let bit = |code| binding(code).unwrap().2;
        assert_eq!(
            movement(bit(Code::KeyA) | bit(Code::KeyD) | bit(Code::KeyW) | bit(Code::KeyI)),
            [0, 0, -4, 0, 1, 0]
        );
        assert_eq!(
            movement(bit(Code::KeyJ) | bit(Code::KeyQ)),
            [-2, 0, 0, 0, 0, -2]
        );
        assert_eq!(
            movement(bit(Code::KeyL) | bit(Code::KeyK) | bit(Code::KeyE)),
            [2, 0, 0, 0, -1, 2]
        );
        assert_eq!(binding(Code::ArrowUp), None);
        assert_eq!(binding(Code::KeyZ), None);
    }
}

pub fn controller() -> ([f64; 6], [f64; 2]) {
    use windows_sys::Win32::UI::Input::XboxController::*;
    let mut state = XINPUT_STATE::default();
    if unsafe { XInputGetState(0, &mut state) } != 0 {
        return ([0.; 6], [0.; 2]);
    }
    let pad = state.Gamepad;
    let stick = |value: i16, deadzone: f64| {
        let value = f64::from(value);
        value.signum() * ((value.abs() - deadzone) / (32767. - deadzone)).clamp(0., 1.)
    };
    let pressed = |button| if pad.wButtons & button != 0 { 1. } else { 0. };
    let trigger = |value: u8| (f64::from(value.saturating_sub(30))) / 225.;
    (
        [
            0.,
            4. * stick(pad.sThumbLX, 7849.) + pressed(XINPUT_GAMEPAD_DPAD_RIGHT)
                - pressed(XINPUT_GAMEPAD_DPAD_LEFT),
            -4. * stick(pad.sThumbLY, 7849.) + pressed(XINPUT_GAMEPAD_DPAD_DOWN)
                - pressed(XINPUT_GAMEPAD_DPAD_UP),
            4. * (trigger(pad.bRightTrigger) - trigger(pad.bLeftTrigger)),
            0.,
            0.,
        ],
        [2. * stick(pad.sThumbRX, 8689.), stick(pad.sThumbRY, 8689.)],
    )
}
