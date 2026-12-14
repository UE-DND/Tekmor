//! Core STM32 toolchain management, `CMake` build orchestration, firmware validation,
//! cross-platform subprocess execution, hardware discovery, serial I/O, localization, and updates.

pub mod arm_elf32;
pub mod cmake_build;
pub mod command_runner;
pub mod cube_bundles;
pub mod cube_cli;
pub mod cube_installation;
pub mod error;
pub mod firmware;
pub mod firmware_image;
pub mod hardware;
pub mod hardware_auto_selection;
pub mod l10n;
pub mod project;
pub mod serial_traffic;
pub mod stm32_workflow;
pub mod updater;

pub use tekmor_workbench;
