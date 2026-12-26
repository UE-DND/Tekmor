use crate::cmake_build::{CMakeBuild, ConfigureMode};
use crate::command_runner::{CancelToken, ToolLog};
use crate::cube_cli::{ChipConnection, ChipInformation, CubeCLI, CubeProgrammer};
use crate::error::{ErrorCode, FlashProgress, OchetosError, ResetState, Result, WriteState};
use crate::firmware::FirmwareUsage;
use crate::firmware_image::FirmwareImage;
use crate::project::{FlashMethod, FlashOptions, ProjectConfiguration};
use std::path::{Path, PathBuf};

/// High-level workflow action executed by [`STM32Workflow`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowAction {
    Inspect,
    Reconfigure,
    Build,
    Run,
    ResetTarget,
    EraseFlash,
    DumpFlash(PathBuf),
    Flash {
        file: PathBuf,
        address: Option<u64>,
        standalone: bool,
    },
}

/// Connection and chip metadata captured together when an operation was confirmed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ConfirmedTarget {
    pub connection: ChipConnection,
    pub chip: ChipInformation,
}

/// Immutable input context for one workflow execution.
#[derive(Clone, Debug)]
pub struct WorkflowContext {
    pub project: Option<PathBuf>,
    pub configuration: ProjectConfiguration,
    pub cube: Option<CubeCLI>,
    pub confirmed_target: Option<ConfirmedTarget>,
    pub target_connection: Option<ChipConnection>,
    /// Forces a fresh `CMake` configure pass for [`WorkflowAction::Build`] and [`WorkflowAction::Run`].
    pub configure_fresh: bool,
}

/// Active granular execution stage emitted to the UI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowStage {
    ListingPresets,
    Configuring,
    Building(String),
    CheckingFirmware,
    ReadingChip,
    ReadingFlash,
    Writing,
    Resetting,
    StartingApplication,
    ResettingTarget,
    Erasing,
}

/// Events emitted synchronously/streamingly during [`STM32Workflow::execute`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowEvent {
    ClearArtifact,
    ToolsReady,
    Stage(WorkflowStage),
    Presets {
        names: Vec<String>,
        selected: Option<String>,
    },
    Targets {
        names: Vec<String>,
        selected: Option<String>,
    },
    BuiltArtifact {
        path: PathBuf,
        usage: Option<FirmwareUsage>,
    },
    SelectedImage {
        path: PathBuf,
        address: Option<u64>,
        standalone: bool,
    },
    ChipRead(ChipConnection, Box<ChipInformation>),
    FirmwareUsage(FirmwareUsage),
    WriteEnded,
    ApplicationStarted,
    FlashProgress(FlashProgress),
}

/// Final workflow result.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WorkflowOutcome {
    Inspected(usize),
    AwaitingTarget,
    Built(PathBuf),
    Flashed,
    TargetReset,
    FlashErased,
    FlashDumped { path: PathBuf, bytes: usize },
}

/// Host interaction bridge for selecting connections, ensuring tools, releasing serial ports,
/// and receiving live [`WorkflowEvent`] updates.
pub trait WorkflowInteraction {
    fn select_flash_connection(&self, method: FlashMethod) -> Result<(ChipConnection, usize)>;

    fn validate_flash_connection(
        &self,
        connection: &ChipConnection,
        method: FlashMethod,
    ) -> Result<()> {
        let (selected, _) = self.select_flash_connection(method)?;
        if &selected == connection {
            Ok(())
        } else {
            Err(OchetosError::coded(
                ErrorCode::TargetChanged,
                "core.cube.targetChanged",
            ))
        }
    }

    fn check_tools(&self, build: bool, programmer: bool, cancel: &CancelToken) -> Result<()>;

    fn prepare_programmer_connection(
        &self,
        _connection: &ChipConnection,
        _cancel: &CancelToken,
    ) -> Result<()> {
        Ok(())
    }

    fn receive(&self, event: WorkflowEvent);
}

struct FlashTarget {
    connection: ChipConnection,
    cube: CubeCLI,
    confirmed_chip: Option<ChipInformation>,
    options: FlashOptions,
}

/// Orders STM32 build, verified programming, and reset operations.
pub struct STM32Workflow {
    builder: CMakeBuild,
    programmer_factory: Box<dyn Fn(CubeCLI) -> CubeProgrammer + Send + Sync>,
}

impl Default for STM32Workflow {
    fn default() -> Self {
        Self::new()
    }
}

impl STM32Workflow {
    pub fn new() -> Self {
        Self::with_builder(CMakeBuild::default(), Box::new(CubeProgrammer::new))
    }

    #[must_use]
    pub fn with_builder(
        builder: CMakeBuild,
        programmer_factory: Box<dyn Fn(CubeCLI) -> CubeProgrammer + Send + Sync>,
    ) -> Self {
        Self {
            builder,
            programmer_factory,
        }
    }

    pub fn execute(
        &self,
        action: WorkflowAction,
        context: &WorkflowContext,
        interaction: &dyn WorkflowInteraction,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<WorkflowOutcome> {
        cancel.check()?;
        context.configuration.validate()?;
        if matches!(
            action,
            WorkflowAction::EraseFlash
                | WorkflowAction::Flash {
                    standalone: true,
                    ..
                }
        ) && context.confirmed_target.is_none()
        {
            return Err(OchetosError::coded(
                ErrorCode::ConfirmRequired,
                "error.confirmRequired",
            ));
        }
        let outcome = match action {
            WorkflowAction::Flash {
                file,
                address,
                standalone,
            } => {
                interaction.check_tools(false, true, cancel)?;
                let target = Self::flash_target(context, interaction)?;
                cancel.check()?;
                interaction.receive(WorkflowEvent::ToolsReady);
                interaction.receive(WorkflowEvent::SelectedImage {
                    path: file.clone(),
                    address,
                    standalone,
                });
                self.flash(&file, address, &target, interaction, cancel, log)?;
                Ok(WorkflowOutcome::Flashed)
            }
            WorkflowAction::ResetTarget
            | WorkflowAction::EraseFlash
            | WorkflowAction::DumpFlash(_) => {
                self.run_target_action(action, context, interaction, cancel, log)
            }
            WorkflowAction::Inspect
            | WorkflowAction::Reconfigure
            | WorkflowAction::Build
            | WorkflowAction::Run => {
                self.configure_and_build(&action, context, interaction, cancel, log)
            }
        };

        if let Err(ref err) = outcome
            && let Some(progress) = err.flash_progress()
        {
            interaction.receive(WorkflowEvent::FlashProgress(progress));
        }
        outcome
    }

    /// Programs a pre-loaded [`FirmwareImage`] without re-reading the file from disk.
    #[expect(
        clippy::too_many_arguments,
        reason = "mirrors execute() parameters plus pre-loaded image"
    )]
    pub fn execute_flash_image(
        &self,
        path: &Path,
        image: &FirmwareImage,
        standalone: bool,
        context: &WorkflowContext,
        interaction: &dyn WorkflowInteraction,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<WorkflowOutcome> {
        cancel.check()?;
        context.configuration.validate()?;
        if standalone && context.confirmed_target.is_none() {
            return Err(OchetosError::coded(
                ErrorCode::ConfirmRequired,
                "error.confirmRequired",
            ));
        }
        interaction.check_tools(false, true, cancel)?;
        let target = Self::flash_target(context, interaction)?;
        cancel.check()?;
        interaction.receive(WorkflowEvent::ToolsReady);
        interaction.receive(WorkflowEvent::SelectedImage {
            path: path.to_path_buf(),
            address: image.binary_address,
            standalone,
        });
        let outcome = self
            .flash_image(image, &target, interaction, cancel, log)
            .map(|()| WorkflowOutcome::Flashed);
        if let Err(ref err) = outcome
            && let Some(progress) = err.flash_progress()
        {
            interaction.receive(WorkflowEvent::FlashProgress(progress));
        }
        outcome
    }

    fn configure_and_build(
        &self,
        action: &WorkflowAction,
        context: &WorkflowContext,
        interaction: &dyn WorkflowInteraction,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<WorkflowOutcome> {
        let Some(ref project) = context.project else {
            return Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.workflow.openProjectFirst",
            ));
        };
        let needs_programmer = matches!(action, WorkflowAction::Run);
        interaction.check_tools(true, needs_programmer, cancel)?;
        let cli = Self::require_cube(context)?;
        let target = if needs_programmer {
            Some(Self::flash_target(context, interaction)?)
        } else {
            None
        };

        interaction.receive(WorkflowEvent::ClearArtifact);
        cancel.check()?;
        interaction.receive(WorkflowEvent::ToolsReady);
        interaction.receive(WorkflowEvent::Stage(WorkflowStage::ListingPresets));

        let mode = match action {
            WorkflowAction::Reconfigure => ConfigureMode::Fresh,
            WorkflowAction::Inspect => ConfigureMode::PreferCached,
            _ if context.configure_fresh => ConfigureMode::Fresh,
            _ => ConfigureMode::Normal,
        };
        let selection = self
            .builder
            .discover_targets(
                project,
                &context.configuration,
                cli,
                mode,
                true,
                cancel,
                log,
                |names, selected| {
                    interaction.receive(WorkflowEvent::Presets {
                        names: names.to_vec(),
                        selected: selected.map(str::to_string),
                    });
                },
                || interaction.receive(WorkflowEvent::Stage(WorkflowStage::Configuring)),
            )?
            .ok_or_else(|| {
                OchetosError::coded(
                    ErrorCode::InvalidConfig,
                    "core.cmake.missingPresetAndToolchain",
                )
            })?;

        let inspecting = matches!(
            action,
            WorkflowAction::Inspect | WorkflowAction::Reconfigure
        );
        let selected_target = CMakeBuild::select_target(
            context.configuration.cmake.target.as_deref(),
            &selection.targets,
            inspecting,
        );
        interaction.receive(WorkflowEvent::Targets {
            names: selection.targets.clone(),
            selected: selected_target.clone(),
        });

        if inspecting {
            return Ok(WorkflowOutcome::Inspected(selection.targets.len()));
        }
        let Some(name) = selected_target else {
            return Ok(WorkflowOutcome::AwaitingTarget);
        };
        interaction.receive(WorkflowEvent::Stage(WorkflowStage::Building(name.clone())));
        let elf = self.builder.build(&name, &selection, cancel, log)?;
        interaction.receive(WorkflowEvent::BuiltArtifact {
            path: elf.clone(),
            usage: None,
        });

        let Some(ref target) = target else {
            return Ok(WorkflowOutcome::Built(elf));
        };
        self.flash(&elf, None, target, interaction, cancel, log)?;
        Ok(WorkflowOutcome::Flashed)
    }

    fn require_cube(context: &WorkflowContext) -> Result<&CubeCLI> {
        context
            .cube
            .as_ref()
            .ok_or_else(|| OchetosError::coded(ErrorCode::ToolMissing, "core.workflow.requireCube"))
    }

    fn flash_target(
        context: &WorkflowContext,
        interaction: &dyn WorkflowInteraction,
    ) -> Result<FlashTarget> {
        let method = context.configuration.flash;
        let connection = if let Some(target) = context
            .target_connection
            .as_ref()
            .or_else(|| context.confirmed_target.as_ref().map(|c| &c.connection))
        {
            if let Some(ref confirmed) = context.confirmed_target
                && &confirmed.connection != target
            {
                return Err(OchetosError::coded(
                    ErrorCode::TargetChanged,
                    "core.cube.targetChanged",
                ));
            }
            interaction.validate_flash_connection(target, method)?;
            target.clone()
        } else {
            interaction.select_flash_connection(method)?.0
        };

        Ok(FlashTarget {
            connection,
            cube: Self::require_cube(context)?.clone(),
            confirmed_chip: context.confirmed_target.as_ref().map(|c| c.chip.clone()),
            options: context.configuration.flash_options.clone(),
        })
    }

    fn connect_and_read_chip(
        &self,
        target: &FlashTarget,
        interaction: &dyn WorkflowInteraction,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<(CubeProgrammer, ChipInformation)> {
        interaction.prepare_programmer_connection(&target.connection, cancel)?;
        let cube = (self.programmer_factory)(target.cube.clone());
        interaction.receive(WorkflowEvent::Stage(WorkflowStage::ReadingChip));
        let info = cube.read_confirming(
            &target.connection,
            target.confirmed_chip.as_ref(),
            &target.options,
            cancel,
            log,
        )?;
        interaction.receive(WorkflowEvent::ChipRead(
            target.connection.clone(),
            Box::new(info.clone()),
        ));
        Ok((cube, info))
    }

    fn flash(
        &self,
        file: &Path,
        address: Option<u64>,
        target: &FlashTarget,
        interaction: &dyn WorkflowInteraction,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        cancel.check()?;
        interaction.receive(WorkflowEvent::Stage(WorkflowStage::CheckingFirmware));
        let image = FirmwareImage::from_file(file, address)?;
        self.flash_image(&image, target, interaction, cancel, log)
    }

    fn flash_image(
        &self,
        image: &FirmwareImage,
        target: &FlashTarget,
        interaction: &dyn WorkflowInteraction,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<()> {
        cancel.check()?;
        let (cube, info) = self.connect_and_read_chip(target, interaction, cancel, log)?;
        image.validate_internal_flash(info.flash_bytes)?;
        cancel.check()?;

        interaction.receive(WorkflowEvent::Stage(WorkflowStage::Writing));
        {
            let _write_guard = std::mem::DropGuard::new(interaction, |host| {
                host.receive(WorkflowEvent::WriteEnded);
            });
            cube.write(
                image,
                &target.connection,
                &info,
                &target.options,
                cancel,
                log,
            )?;
        }

        interaction.receive(WorkflowEvent::FlashProgress(FlashProgress::new(
            WriteState::Verified,
            ResetState::NotAttempted,
        )));
        if let Some(capacity) = info.flash_bytes {
            interaction.receive(WorkflowEvent::FirmwareUsage(FirmwareUsage {
                flash_bytes: image.byte_count(),
                flash_capacity: capacity,
            }));
        }

        match target.connection {
            ChipConnection::Swd(_) => {
                interaction.receive(WorkflowEvent::Stage(WorkflowStage::Resetting));
                cube.reset(
                    &target.connection,
                    Some(&info),
                    &target.options,
                    cancel,
                    log,
                )?;
                interaction.receive(WorkflowEvent::FlashProgress(FlashProgress::new(
                    WriteState::Verified,
                    ResetState::Confirmed,
                )));
            }
            ChipConnection::Uart(_) | ChipConnection::Dfu(_) => {
                if let Some(start_addr) = image.application_start_address() {
                    interaction.receive(WorkflowEvent::Stage(WorkflowStage::StartingApplication));
                    match cube.start_application(
                        &target.connection,
                        start_addr,
                        &target.options,
                        cancel,
                        log,
                    ) {
                        Ok(()) => interaction.receive(WorkflowEvent::ApplicationStarted),
                        Err(OchetosError::Cancelled) => return Err(OchetosError::Cancelled),
                        Err(err) => {
                            // Write is already verified; log bootloader start failure without failing flash.
                            log(&format!("{err}\n"));
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn run_target_action(
        &self,
        action: WorkflowAction,
        context: &WorkflowContext,
        interaction: &dyn WorkflowInteraction,
        cancel: &CancelToken,
        log: &ToolLog,
    ) -> Result<WorkflowOutcome> {
        interaction.check_tools(false, true, cancel)?;
        let target = Self::flash_target(context, interaction)?;
        if matches!(action, WorkflowAction::ResetTarget)
            && !matches!(target.connection, ChipConnection::Swd(_))
        {
            return Err(OchetosError::coded(
                ErrorCode::InvalidConfig,
                "core.cube.requiresSWD",
            ));
        }
        let (cube, info) = self.connect_and_read_chip(&target, interaction, cancel, log)?;
        match action {
            WorkflowAction::ResetTarget => {
                interaction.receive(WorkflowEvent::Stage(WorkflowStage::ResettingTarget));
                cube.reset_target(&target.connection, &info, &target.options, cancel, log)?;
                Ok(WorkflowOutcome::TargetReset)
            }
            WorkflowAction::EraseFlash => {
                cancel.check()?;
                interaction.receive(WorkflowEvent::Stage(WorkflowStage::Erasing));
                let _guard = std::mem::DropGuard::new(interaction, |host| {
                    host.receive(WorkflowEvent::WriteEnded);
                });
                cube.erase(&target.connection, &info, &target.options, cancel, log)?;
                Ok(WorkflowOutcome::FlashErased)
            }
            WorkflowAction::DumpFlash(destination) => {
                interaction.receive(WorkflowEvent::Stage(WorkflowStage::ReadingFlash));
                let bytes = cube.dump_flash(
                    &target.connection,
                    &info,
                    &destination,
                    &target.options,
                    cancel,
                    log,
                )?;
                Ok(WorkflowOutcome::FlashDumped {
                    path: destination,
                    bytes,
                })
            }
            _ => unreachable!(),
        }
    }
}
