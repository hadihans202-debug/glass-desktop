//! One model file of the owner's in Windows' own engine (`Windows.AI.MachineLearning`). It lives
//! as long as the [`Engine`]: make one when it is needed, on a worker, and drop it after.
use std::path::{Path, PathBuf};
use windows::{
    AI::MachineLearning::*,
    core::{HSTRING, Interface, Result},
};

/// The low-power graphics chip first, then the processor.
pub(super) const DEVICES: [LearningModelDeviceKind; 2] = [
    LearningModelDeviceKind::DirectXMinPower,
    LearningModelDeviceKind::Cpu,
];

/// Where Glass looks for a model file the installer copied: `%LOCALAPPDATA%\GlassV2\Models`.
/// The tests of this crate look in `GLASS_MODELS_DIR` only, and do nothing without it; other
/// crates' tests get the normal place.
pub(super) fn model(folder: &str, file: &str) -> Option<PathBuf> {
    let root = if cfg!(test) {
        PathBuf::from(std::env::var_os("GLASS_MODELS_DIR")?)
    } else {
        PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join(r"GlassV2\Models")
    };
    let path = root.join(folder).join(file);
    path.is_file().then_some(path)
}

pub(super) struct Engine {
    model: LearningModel,
    session: LearningModelSession,
}
impl Engine {
    /// Needs a multithreaded COM thread ([`crate::status::Worker`]) that outlives it.
    pub(super) fn load(file: &Path, on: LearningModelDeviceKind) -> Result<Self> {
        static KEPT: std::sync::Once = std::sync::Once::new();
        // Never undone on purpose: when the last COM thread ends, Windows unloads the engine while
        // the `windows` crate still holds its entry points, and the second model of this process
        // would crash it (seen here on 27 Dec 2026).
        KEPT.call_once(|| {
            // SAFETY: a plain call; without it only the crash above is not prevented.
            let _ = unsafe { windows::Win32::System::Com::CoIncrementMTAUsage() };
        });
        let model = LearningModel::LoadFromFilePath(&HSTRING::from(file))?;
        let device = LearningModelDevice::Create(on)?;
        let session = LearningModelSession::CreateFromModelOnDevice(&model, &device)?;
        Ok(Self { model, session })
    }
    /// The model's first output for its first input: planes of `[height, width]` in red, green,
    /// blue.
    pub(super) fn run(&self, [h, w]: [usize; 2], planes: &[f32]) -> Result<Vec<f32>> {
        let binding = LearningModelBinding::CreateFromSession(&self.session)?;
        let input = self.model.InputFeatures()?.GetAt(0)?;
        let half = input.cast::<TensorFeatureDescriptor>()?.TensorKind()? == TensorKind::Float16;
        let shape = windows_collections::IIterable::<i64>::from(vec![1, 3, h as i64, w as i64]);
        if half {
            binding.Bind(
                &input.Name()?,
                &TensorFloat16Bit::CreateFromArray(&shape, planes)?,
            )?;
        } else {
            binding.Bind(
                &input.Name()?,
                &TensorFloat::CreateFromArray(&shape, planes)?,
            )?;
        }
        let result = self.session.Evaluate(&binding, &HSTRING::new())?;
        let out = result
            .Outputs()?
            .Lookup(&self.model.OutputFeatures()?.GetAt(0)?.Name()?)?;
        let values = match out.cast::<TensorFloat>() {
            Ok(t) => t.GetAsVectorView()?,
            Err(_) => out.cast::<TensorFloat16Bit>()?.GetAsVectorView()?,
        };
        let mut all = vec![0f32; values.Size()? as usize];
        let got = values.GetMany(0, &mut all)? as usize;
        all.truncate(got);
        Ok(all)
    }
}
impl Drop for Engine {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.model.Close();
    }
}

/// Runs the one test `name` again in a process of its own: with every other test's leftovers the
/// engine's unload at exit once ended the whole test run. True: this is that process, go on.
#[cfg(test)]
pub(super) fn alone(name: &str) -> bool {
    if std::env::var_os("GLASS_MODEL_ALONE").is_some() {
        return true;
    }
    let done = std::process::Command::new(std::env::current_exe().expect("the tests"))
        .args(["--exact", name, "--nocapture", "--test-threads=1"])
        .env("GLASS_MODEL_ALONE", "1")
        .status()
        .expect("a child");
    assert!(done.success(), "{name}");
    false
}
