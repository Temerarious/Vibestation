//! Exports under XInput 1.4's own names and ordinals.
fn main() {
    for (name, func, ordinal) in [
        ("XInputGetState", "vs5x_get_state", 2),
        ("XInputSetState", "vs5x_set_state", 3),
        ("XInputGetCapabilities", "vs5x_get_capabilities", 4),
        ("XInputEnable", "vs5x_enable", 5),
        ("XInputGetBatteryInformation", "vs5x_get_battery", 7),
        ("XInputGetKeystroke", "vs5x_get_keystroke", 8),
    ] {
        println!("cargo:rustc-cdylib-link-arg=/EXPORT:{name}={func},@{ordinal}");
    }
    println!("cargo:rustc-cdylib-link-arg=/EXPORT:XInputGetStateEx=vs5x_get_state_ex,@100,NONAME");
    println!("cargo:rustc-cdylib-link-arg=/EXPORT:XInputGetCapabilitiesEx=vs5x_get_capabilities_ex,@108,NONAME");
}
