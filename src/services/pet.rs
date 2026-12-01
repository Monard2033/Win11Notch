use crate::config::PetKind;
use crate::state::{AppState, NoticeKind, PetAction, PetState};

/// Advance the resting pet animation state by `dt` seconds.
#[inline]
pub fn step_pet(pet: &mut PetState, dt: f32) {
    pet.step(dt);
}

/// Return a cute short reaction string for the given pet kind.
pub fn pet_greeting(kind: PetKind) -> &'static str {
    match kind {
        PetKind::Cat => "Purr! ♥",
        PetKind::Dog => "Woof! ♥",
        PetKind::Bunny => "Hop! ♥",
    }
}

/// Trigger a playful interaction when the user clicks on the resting pet.
pub fn interact_pet(state: &AppState) {
    if let Ok(mut s) = state.lock() {
        let kind = s.config.pet;
        match s.pet.action {
            PetAction::Nap | PetAction::Sit => {
                s.pet.action = PetAction::Walk;
                s.pet.action_timer = 5.0;
                s.pet.facing_right = !s.pet.facing_right;
            }
            PetAction::Walk => {
                s.pet.action = PetAction::Blink;
                s.pet.action_timer = 1.0;
            }
            PetAction::Blink => {
                s.pet.action = PetAction::Walk;
                s.pet.action_timer = 4.5;
                s.pet.facing_right = !s.pet.facing_right;
            }
        }
        s.pet.frame = s.pet.frame.wrapping_add(1);
        s.push_notice(kind.label(), pet_greeting(kind), None, NoticeKind::Info);
        s.dirty_island = true;
    }
}
