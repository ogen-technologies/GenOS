"""Advisory dependency diagnosis from a normalized native observation.

These findings never execute a command, select MMIO or authorize deployment.
Installed-OS declarations cannot satisfy a native dependency checkpoint.
"""
def peripheral(observation):
    identifier = observation.get("id", "unknown")
    if observation.get("source") != "fresh-native-session":
        return [{"code":"native-source-required","peripheral":identifier,
                 "next":"Collect a session-bound native dependency observation","automatic_action":False}]
    findings = []
    def add(code, next_step):
        findings.append({"code":code,"peripheral":identifier,"next":next_step,
                         "automatic_action":False})
    if observation.get("power_ready") is False:
        add("peripheral-unpowered", "Establish ownership of all shared rail consumers; initialize the declared supply without changing its voltage")
    if observation.get("pinmux_ready") is False:
        add("peripheral-pinmux-mismatch", "Validate the actual bus pin functions and restore their previous state after the test")
    if observation.get("bus_error") not in (None,0):
        add("peripheral-bus-error", "Compare raw controller status with power, clocks, pinmux and reset captured in the same native session")
    if observation.get("firmware_ready") is False and observation.get("bus_error") == 0:
        add("peripheral-firmware-unready", "Validate exact controller firmware, boot timing and reset sequence")
    if observation.get("contacts_observed") is True and observation.get("ui_integrated") is False:
        if observation.get('calibration_ready') is True:
            add('input-ui-verification-required','Verify a complete down/up gesture delivered to the neutral HAL and actual UI response')
        else:
            add("input-calibration-and-hal-required", "Calibrate sensor coordinates and integrate bounded neutral input events with cancellation on errors")
    elif observation.get("frames_observed") is True and observation.get("contacts_observed") is False:
        if observation.get('calibration_ready') is True:
            add('input-not-sampled','Measured profile loaded; no touch gesture was sampled during this hardware measurement')
        else:
            add("contact-sampling-required", "Collect explicit calibration contacts; a zero-contact frame does not verify touch response")
    return findings
