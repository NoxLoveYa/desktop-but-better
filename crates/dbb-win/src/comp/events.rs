//! System settings the glass follows, through `UISettings`: "Transparency effects"
//! (`AdvancedEffectsEnabled`), the app theme (`ColorValuesChanged`) and "Animation effects"
//! (`AnimationsEnabled`). The accent colour (`SystemWatch::accent`) changes with `ColorValuesChanged`.
//!
//! The handlers of `UISettings` run on a **thread-pool thread**, not on the UI thread. The callback
//! given to [`SystemWatch::new`] must only forward the event (post a window message, set a flag);
//! the UI thread then reads [`SystemWatch::snapshot`] and acts. With "transparency effects" off DWM
//! keeps blurring the host backdrop (S1a), so the reaction is ours: `GlassSprite::set_fallback`.

use std::sync::Arc;

use windows::{
    core::IInspectable,
    Foundation::TypedEventHandler,
    UI::{
        Color,
        ViewManagement::{UIColorType, UISettings, UISettingsAnimationsEnabledChangedEventArgs},
    },
};

use super::error::CompError;

/// Something in the system settings changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemEvent {
    /// "Transparency effects" changed; the new value.
    AdvancedEffects(bool),
    /// The colour values changed: the app theme, the accent colour.
    ColorValues,
    /// "Animation effects" changed; the new value.
    Animations(bool),
}

/// The settings as they are now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemSnapshot {
    /// "Transparency effects" on. Off means the glass shows its opaque fallback.
    pub advanced_effects: bool,
    /// "Animation effects" on. Off means no animation, jump to the end.
    pub animations: bool,
    /// The app theme is dark (`UIColorType::Foreground` is light). Option B's `scheme` auto follows
    /// it, since the host backdrop cannot be read back.
    pub dark_theme: bool,
}

/// True when `foreground`, the system's text colour for apps, is closer to white than to black:
/// the app theme is dark.
pub fn is_dark_theme(foreground: Color) -> bool {
    let c = |v: u8| f32::from(v) / 255.0;
    let luma = 0.2126 * c(foreground.R) + 0.7152 * c(foreground.G) + 0.0722 * c(foreground.B);
    luma > 0.5
}

/// A `UIColorType::Accent` colour as straight RGB bytes (the alpha is dropped).
pub fn accent_rgb(c: Color) -> [u8; 3] {
    [c.R, c.G, c.B]
}

/// A `UISettings` with change handlers; they are removed on drop.
pub struct SystemWatch {
    settings: UISettings,
    tokens: [i64; 3],
}

impl SystemWatch {
    /// Registers the three handlers. `on_event` runs on a thread-pool thread, possibly several
    /// at once.
    pub fn new(on_event: impl Fn(SystemEvent) + Send + Sync + 'static) -> Result<Self, CompError> {
        let settings = UISettings::new().map_err(CompError::at("UISettings::new"))?;
        let on_event: Arc<dyn Fn(SystemEvent) + Send + Sync> = Arc::new(on_event);

        let (s, f) = (settings.clone(), on_event.clone());
        let effects = settings
            .AdvancedEffectsEnabledChanged(&TypedEventHandler::<UISettings, IInspectable>::new(
                move |_, _| {
                    // Unreadable counts as on: the glass stays as it is.
                    f(SystemEvent::AdvancedEffects(
                        s.AdvancedEffectsEnabled().unwrap_or(true),
                    ));
                    Ok(())
                },
            ))
            .map_err(CompError::at("AdvancedEffectsEnabledChanged"))?;

        let f = on_event.clone();
        let colors = settings
            .ColorValuesChanged(&TypedEventHandler::<UISettings, IInspectable>::new(
                move |_, _| {
                    f(SystemEvent::ColorValues);
                    Ok(())
                },
            ))
            .map_err(CompError::at("ColorValuesChanged"));
        let colors = match colors {
            Ok(token) => token,
            Err(e) => {
                let _ = settings.RemoveAdvancedEffectsEnabledChanged(effects);
                return Err(e);
            }
        };

        let (s, f) = (settings.clone(), on_event);
        let animations = settings
            .AnimationsEnabledChanged(&TypedEventHandler::<
                UISettings,
                UISettingsAnimationsEnabledChangedEventArgs,
            >::new(move |_, _| {
                f(SystemEvent::Animations(
                    s.AnimationsEnabled().unwrap_or(true),
                ));
                Ok(())
            }))
            .map_err(CompError::at("AnimationsEnabledChanged"));
        let animations = match animations {
            Ok(token) => token,
            Err(e) => {
                let _ = settings.RemoveAdvancedEffectsEnabledChanged(effects);
                let _ = settings.RemoveColorValuesChanged(colors);
                return Err(e);
            }
        };
        Ok(Self {
            settings,
            tokens: [effects, colors, animations],
        })
    }

    /// The settings now. A value the system does not give counts as the default (effects on,
    /// animations on, light theme).
    pub fn snapshot(&self) -> SystemSnapshot {
        SystemSnapshot {
            advanced_effects: self.settings.AdvancedEffectsEnabled().unwrap_or(true),
            animations: self.settings.AnimationsEnabled().unwrap_or(true),
            dark_theme: self
                .settings
                .GetColorValue(UIColorType::Foreground)
                .map(is_dark_theme)
                .unwrap_or(false),
        }
    }

    /// The Windows accent colour now (`UIColorType::Accent`); `None` when the system does not give it. It changes with
    /// [`SystemEvent::ColorValues`].
    pub fn accent(&self) -> Option<[u8; 3]> {
        self.settings
            .GetColorValue(UIColorType::Accent)
            .ok()
            .map(accent_rgb)
    }
}

impl Drop for SystemWatch {
    fn drop(&mut self) {
        let [effects, colors, animations] = self.tokens;
        let _ = self.settings.RemoveAdvancedEffectsEnabledChanged(effects);
        let _ = self.settings.RemoveColorValuesChanged(colors);
        let _ = self.settings.RemoveAnimationsEnabledChanged(animations);
    }
}

#[cfg(test)]
mod tests;
