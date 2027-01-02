//! Voice loop, push-to-talk, barge-in, privacy shutters and takeover.
//!
//! State transitions are pure and deterministic so the overlay, CLI and tests
//! share one source of truth.

use serde::{Deserialize, Serialize};

/// Voice loop state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum VoiceState {
    /// Nothing is listening or speaking.
    Idle,
    /// Microphone is hot; speech is being captured.
    Listening,
    /// Speech ended; the action or answer is being planned.
    Thinking,
    /// The answer is being spoken.
    Speaking,
}

/// Visible privacy state for the microphone and screen-capture shutters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct PrivacyState {
    /// True while speech is being captured.
    pub mic_active: bool,
    /// True while screen capture is active.
    pub screen_active: bool,
}

/// Push-to-talk voice session with barge-in and visible shutters.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VoiceSession {
    state: VoiceState,
    ptt_held: bool,
    wake_enabled: bool,
    mic_active: bool,
    screen_active: bool,
    tts_playing: bool,
    barge_in_count: u64,
    tts_stop_requests: u64,
}

impl Default for VoiceSession {
    fn default() -> Self {
        Self {
            state: VoiceState::Idle,
            ptt_held: false,
            wake_enabled: false,
            mic_active: false,
            screen_active: false,
            tts_playing: false,
            barge_in_count: 0,
            tts_stop_requests: 0,
        }
    }
}

impl VoiceSession {
    /// Creates an idle session with closed shutters.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Current voice state.
    #[must_use]
    pub const fn state(&self) -> VoiceState {
        self.state
    }

    /// Visible microphone and capture shutter state.
    #[must_use]
    pub const fn privacy(&self) -> PrivacyState {
        PrivacyState { mic_active: self.mic_active, screen_active: self.screen_active }
    }

    /// True while TTS is playing.
    #[must_use]
    pub const fn is_speaking(&self) -> bool {
        self.tts_playing
    }

    /// Number of successful barge-ins since creation.
    #[must_use]
    pub const fn barge_in_count(&self) -> u64 {
        self.barge_in_count
    }

    /// Enables or disables the optional wake word.
    pub fn set_wake_enabled(&mut self, enabled: bool) {
        self.wake_enabled = enabled;
    }

    /// Push-to-talk press: open the microphone and start listening.
    ///
    /// Pressing while the Pilot speaks is a barge-in: TTS stops immediately.
    pub fn push_to_talk_start(&mut self) -> VoiceState {
        if self.state == VoiceState::Speaking {
            self.stop_tts_and_count_barge_in();
        }
        self.ptt_held = true;
        self.mic_active = true;
        self.state = VoiceState::Listening;
        self.state
    }

    /// Push-to-talk release: close the microphone and start thinking.
    pub fn push_to_talk_end(&mut self) -> VoiceState {
        self.ptt_held = false;
        self.mic_active = false;
        if self.state == VoiceState::Listening {
            self.state = VoiceState::Thinking;
        }
        self.state
    }

    /// Optional wake-word detection. Returns true only when wake is enabled.
    pub fn wake_word_detected(&mut self) -> bool {
        if !self.wake_enabled {
            return false;
        }
        if self.state == VoiceState::Speaking {
            self.stop_tts_and_count_barge_in();
        }
        self.ptt_held = false;
        self.mic_active = true;
        self.state = VoiceState::Listening;
        true
    }

    /// Marks thinking as complete. If `speak` is true, TTS starts.
    pub fn finish_thinking(&mut self, speak: bool) -> VoiceState {
        if self.state != VoiceState::Thinking {
            return self.state;
        }
        self.mic_active = false;
        if speak {
            self.tts_playing = true;
            self.state = VoiceState::Speaking;
        } else {
            self.tts_playing = false;
            self.state = VoiceState::Idle;
        }
        self.state
    }

    /// Barge-in: the user speaks while the Pilot is thinking or speaking.
    ///
    /// Running TTS stops, the new utterance replaces the old turn, and the
    /// microphone becomes active. Returns false when there was nothing to
    /// interrupt.
    pub fn barge_in(&mut self) -> bool {
        if !matches!(self.state, VoiceState::Thinking | VoiceState::Speaking) {
            return false;
        }
        if self.tts_playing {
            self.stop_tts_and_count_barge_in();
        } else {
            self.barge_in_count += 1;
        }
        self.ptt_held = false;
        self.mic_active = true;
        self.state = VoiceState::Listening;
        true
    }

    /// Natural end of TTS playback.
    pub fn finish_speaking(&mut self) -> VoiceState {
        if self.state == VoiceState::Speaking {
            self.tts_playing = false;
            self.mic_active = false;
            self.state = VoiceState::Idle;
        }
        self.state
    }

    /// Consumes a pending TTS-stop request. The audio layer polls this flag.
    pub fn take_tts_stop(&mut self) -> bool {
        let pending = self.tts_stop_requests > 0;
        self.tts_stop_requests = 0;
        pending
    }

    /// Manual microphone shutter. Opening it without PTT is only for testing or
    /// an explicit wake toggle; closing it stops listening.
    pub fn set_mic_shutter(&mut self, open: bool) {
        self.mic_active = open;
        if !open && self.state == VoiceState::Listening {
            self.state = VoiceState::Idle;
            self.ptt_held = false;
        }
    }

    /// Screen-capture shutter, shown separately from the microphone.
    pub fn set_screen_capture(&mut self, active: bool) {
        self.screen_active = active;
    }

    /// Aborts everything immediately (stop/takeover) and closes both shutters.
    pub fn emergency_stop(&mut self) -> VoiceState {
        self.tts_playing = false;
        if self.tts_stop_requests > 0 || self.state == VoiceState::Speaking {
            self.tts_stop_requests = self.tts_stop_requests.saturating_add(1);
        }
        self.mic_active = false;
        self.screen_active = false;
        self.ptt_held = false;
        self.state = VoiceState::Idle;
        self.state
    }

    fn stop_tts_and_count_barge_in(&mut self) {
        self.tts_playing = false;
        self.tts_stop_requests = self.tts_stop_requests.saturating_add(1);
        self.barge_in_count += 1;
    }
}

/// Maximum time from a stop signal to an aborted action, in milliseconds.
pub const STOP_LATENCY_BUDGET_MS: u64 = 20;

/// Physical or spoken stop gesture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopSignal {
    /// Escape key.
    Escape,
    /// Spoken "stop"/"stopp".
    StopPhrase,
    /// Fast left-right mouse shake.
    MouseShake,
    /// Keyboard or mouse input by the user while the agent drives.
    UserInput,
    /// Red stop button or overlay control.
    StopButton,
}

/// Why takeover happened.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StopReason {
    /// Escape key.
    Escape,
    /// Spoken stop phrase.
    StopPhrase,
    /// Mouse shake.
    MouseShake,
    /// User took over mouse or keyboard.
    UserInput,
    /// Stop button.
    StopButton,
}

impl StopSignal {
    /// Maps a signal to the recorded reason.
    #[must_use]
    pub const fn reason(self) -> StopReason {
        match self {
            Self::Escape => StopReason::Escape,
            Self::StopPhrase => StopReason::StopPhrase,
            Self::MouseShake => StopReason::MouseShake,
            Self::UserInput => StopReason::UserInput,
            Self::StopButton => StopReason::StopButton,
        }
    }
}

/// Recorded stop event.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StopEvent {
    /// Which gesture stopped the run.
    pub reason: StopReason,
    /// Latency budget the runtime must meet.
    pub latency_budget_ms: u64,
    /// Always true: a stop pauses the agent on the spot.
    pub paused_agent: bool,
}

/// Takeover state: the user's input pauses the agent immediately.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TakeoverState {
    driving: bool,
    paused: bool,
    last_stop: Option<StopEvent>,
    stop_count: u64,
}

impl TakeoverState {
    /// Creates an idle takeover controller.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Arms the controller when the agent starts driving the desktop.
    pub fn start_driving(&mut self) {
        self.driving = true;
        self.paused = false;
    }

    /// True while the agent is driving and has not been paused.
    #[must_use]
    pub const fn is_driving(&self) -> bool {
        self.driving && !self.paused
    }

    /// True after a stop gesture until `resume`.
    #[must_use]
    pub const fn is_paused(&self) -> bool {
        self.paused
    }

    /// Most recent stop event.
    #[must_use]
    pub const fn last_stop(&self) -> Option<&StopEvent> {
        self.last_stop.as_ref()
    }

    /// Number of stops observed while driving.
    #[must_use]
    pub const fn stop_count(&self) -> u64 {
        self.stop_count
    }

    /// Observes a stop gesture. Returns an event only when the agent was
    /// actually driving; a paused controller ignores repeat gestures.
    pub fn observe(&mut self, signal: StopSignal) -> Option<StopEvent> {
        if !self.is_driving() {
            return None;
        }
        let event = StopEvent {
            reason: signal.reason(),
            latency_budget_ms: STOP_LATENCY_BUDGET_MS,
            paused_agent: true,
        };
        self.paused = true;
        self.stop_count += 1;
        self.last_stop = Some(event.clone());
        Some(event)
    }

    /// Resumes driving after a pause; requires an explicit user action.
    pub fn resume(&mut self) {
        if self.driving {
            self.paused = false;
        }
    }

    /// Stops driving entirely.
    pub fn stop_driving(&mut self) {
        self.driving = false;
        self.paused = false;
    }
}

/// Recognises short spoken stop phrases in English and German.
#[must_use]
pub fn is_stop_phrase(text: &str) -> bool {
    let normalized = text.trim().trim_end_matches(['.', '!', '?']).to_lowercase();
    let compact = normalized.split_whitespace().collect::<Vec<_>>().join(" ");
    matches!(
        compact.as_str(),
        "stop"
            | "stopp"
            | "stop now"
            | "stop it"
            | "sofort stopp"
            | "halt"
            | "anhalten"
            | "cancel"
            | "abort"
            | "abbruch"
    )
}

/// Detects a quick left-right mouse shake used as a takeover gesture.
///
/// Samples are `(timestamp_ms, x, y)`. A shake needs at least three direction
/// reversals on the dominant axis within 400 ms and at least 120 px of travel.
#[must_use]
pub fn detect_mouse_shake(samples: &[(u64, i32, i32)]) -> bool {
    if samples.len() < 4 {
        return false;
    }
    let first_time = samples[0].0;
    let last_time = samples[samples.len() - 1].0;
    if last_time.saturating_sub(first_time) > 400 {
        return false;
    }
    let mut reversals = 0u32;
    let mut distance = 0f64;
    let mut last_direction = 0i8;
    for pair in samples.windows(2) {
        let dt = pair[1].0.saturating_sub(pair[0].0);
        if dt > 250 {
            return false;
        }
        let dx = f64::from(pair[1].1 - pair[0].1);
        let dy = f64::from(pair[1].2 - pair[0].2);
        let step = (dx * dx + dy * dy).sqrt();
        if step < 6.0 {
            continue;
        }
        distance += step;
        let direction = if dx.abs() >= dy.abs() {
            if dx > 0.0 { 1 } else { -1 }
        } else if dy > 0.0 {
            2
        } else {
            -2
        };
        if last_direction != 0
            && direction != last_direction
            && direction.abs() == last_direction.abs()
        {
            reversals += 1;
        }
        last_direction = direction;
    }
    reversals >= 3 && distance >= 120.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_to_talk_opens_and_closes_the_microphone_shutter() {
        let mut voice = VoiceSession::new();
        assert_eq!(voice.privacy(), PrivacyState { mic_active: false, screen_active: false });
        assert_eq!(voice.push_to_talk_start(), VoiceState::Listening);
        assert!(voice.privacy().mic_active);
        assert_eq!(voice.push_to_talk_end(), VoiceState::Thinking);
        assert!(!voice.privacy().mic_active);
        assert_eq!(voice.finish_thinking(true), VoiceState::Speaking);
        assert!(voice.is_speaking());
        assert_eq!(voice.finish_speaking(), VoiceState::Idle);
        assert!(!voice.is_speaking());
    }

    #[test]
    fn wake_word_is_opt_in() {
        let mut voice = VoiceSession::new();
        assert!(!voice.wake_word_detected());
        assert_eq!(voice.state(), VoiceState::Idle);
        voice.set_wake_enabled(true);
        assert!(voice.wake_word_detected());
        assert_eq!(voice.state(), VoiceState::Listening);
        assert!(voice.privacy().mic_active);
    }

    #[test]
    fn barge_in_stops_tts_and_starts_listening() {
        let mut voice = VoiceSession::new();
        voice.push_to_talk_start();
        voice.push_to_talk_end();
        voice.finish_thinking(true);
        assert!(voice.is_speaking());
        assert!(voice.barge_in());
        assert_eq!(voice.state(), VoiceState::Listening);
        assert!(!voice.is_speaking());
        assert!(voice.take_tts_stop());
        assert!(!voice.take_tts_stop());
        assert_eq!(voice.barge_in_count(), 1);
        assert!(voice.privacy().mic_active);
        assert!(!voice.barge_in());
    }

    #[test]
    fn push_to_talk_during_speech_also_barges_in() {
        let mut voice = VoiceSession::new();
        voice.push_to_talk_start();
        voice.push_to_talk_end();
        voice.finish_thinking(true);
        assert_eq!(voice.push_to_talk_start(), VoiceState::Listening);
        assert!(!voice.is_speaking());
        assert!(voice.take_tts_stop());
        assert_eq!(voice.barge_in_count(), 1);
    }

    #[test]
    fn privacy_shutters_are_independent_and_emergency_stop_closes_both() {
        let mut voice = VoiceSession::new();
        voice.set_screen_capture(true);
        voice.set_mic_shutter(true);
        assert_eq!(voice.privacy(), PrivacyState { mic_active: true, screen_active: true });
        voice.emergency_stop();
        assert_eq!(voice.privacy(), PrivacyState { mic_active: false, screen_active: false });
        assert_eq!(voice.state(), VoiceState::Idle);
    }

    #[test]
    fn takeover_pauses_immediately_on_any_stop_signal() {
        let mut takeover = TakeoverState::new();
        assert!(takeover.observe(StopSignal::Escape).is_none());
        takeover.start_driving();
        assert!(takeover.is_driving());
        let event = takeover.observe(StopSignal::UserInput).expect("stop event");
        assert_eq!(event.reason, StopReason::UserInput);
        assert!(event.paused_agent);
        assert_eq!(event.latency_budget_ms, 20);
        assert!(!takeover.is_driving());
        assert!(takeover.is_paused());
        assert!(takeover.observe(StopSignal::Escape).is_none());
        assert_eq!(takeover.stop_count(), 1);
        takeover.resume();
        assert!(takeover.is_driving());
        let event = takeover.observe(StopSignal::MouseShake).expect("stop event");
        assert_eq!(event.reason, StopReason::MouseShake);
        takeover.stop_driving();
        assert!(!takeover.is_driving());
    }

    #[test]
    fn stop_phrases_cover_english_and_german() {
        for phrase in ["stop", "Stop!", "stopp", "sofort stopp", "halt", "abbruch", "cancel"] {
            assert!(is_stop_phrase(phrase), "{phrase}");
        }
        for phrase in ["stop the tests later", "nonstop", "please continue"] {
            assert!(!is_stop_phrase(phrase), "{phrase}");
        }
    }

    #[test]
    fn mouse_shake_detection_distinguishes_shaking_from_straight_motion() {
        let shake = [(0, 100, 100), (20, 160, 100), (40, 110, 100), (60, 170, 100), (80, 120, 100)];
        assert!(detect_mouse_shake(&shake));
        let straight = [(0, 100, 100), (20, 160, 100), (40, 220, 100), (60, 280, 100)];
        assert!(!detect_mouse_shake(&straight));
        assert!(!detect_mouse_shake(&shake[..3]));
        let slow =
            [(0, 100, 100), (200, 160, 100), (400, 110, 100), (600, 170, 100), (800, 120, 100)];
        assert!(!detect_mouse_shake(&slow));
    }
}
