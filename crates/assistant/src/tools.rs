use crate::{Error, Result, Role, Scope, Stamp, Words};
use alloc::vec::Vec;
use gen_app_contract::{
    actions,
    authoring::ports::{ProjectRevision, Request as AuthoringRequest},
};
use gen_studio::Command;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Screen {
    Home,
    Applications,
    Supervision,
    Settings,
    Communication,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Topic {
    Capabilities,
    Controls,
    Applications,
    CurrentView,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Control {
    EnergySaver,
    Wifi,
    Bluetooth,
    Airplane,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ToolKind {
    OsInspect,
    OsNavigate,
    OsControl,
    OsAction,
    StudioInspect,
    StudioValidate,
    StudioNavigate,
    StudioPatch,
    StudioAuthoring,
}
pub struct Descriptor {
    pub name: &'static str,
    pub kind: ToolKind,
    pub arguments: &'static str,
}
pub const CATALOG: [Descriptor; 9] = [
    Descriptor {
        name: "os.inspect",
        kind: ToolKind::OsInspect,
        arguments: "topic: capabilities|controls|applications|current-view",
    },
    Descriptor {
        name: "os.navigate",
        kind: ToolKind::OsNavigate,
        arguments: "screen: home|applications|supervision|settings|communication",
    },
    Descriptor {
        name: "os.control",
        kind: ToolKind::OsControl,
        arguments: "control: energy-saver|wifi|bluetooth|airplane; enabled: boolean",
    },
    Descriptor {
        name: "os.action",
        kind: ToolKind::OsAction,
        arguments: "application: 64 lowercase hex digits; action: nonzero u16; arguments: at most three text(64 bytes)|integer|boolean",
    },
    Descriptor {
        name: "studio.inspect",
        kind: ToolKind::StudioInspect,
        arguments: "empty object; project fixed by host context",
    },
    Descriptor {
        name: "studio.validate",
        kind: ToolKind::StudioValidate,
        arguments: "empty object; project fixed by host context",
    },
    Descriptor {
        name: "studio.navigate",
        kind: ToolKind::StudioNavigate,
        arguments: "page: nonzero u32 in current project",
    },
    Descriptor {
        name: "studio.patch",
        kind: ToolKind::StudioPatch,
        arguments: "commands:1..8 objects. op=rename{name},version{version},label{node,label},insert{node,parent,component,label},move{node,parent},remove{node},property{node,property,value},action{node,action},page{page,root,label},remove-page{page},provider{id,name},connection{id,provider,name,transport,host,port,tls,allow_cleartext,authentication,slot?},request{id,connection,kind,timeout_ms,output?,method?,path?,topic?,qos?,subscribe?,retain?,framing?,length?},memory{id,provider,name,kind,persistent,initial},controller{id,provider,name,steps},binding{node,property,value?|source?|source_path?|formula?|millionths?}. Braces list fields in addition to op. Review required; credentials only logical slots, never secrets.",
    },
    Descriptor {
        name: "studio.authoring",
        kind: ToolKind::StudioAuthoring,
        arguments: "operation: validate|build|review|submit|reconcile; architecture: aarch64|x86_64 for build only; artifact: 64 lowercase hex digits for review|submit|reconcile only",
    },
];
pub fn catalogue(role: Role, domain: crate::Domain) -> impl Iterator<Item = &'static Descriptor> {
    CATALOG
        .iter()
        .filter(move |entry| entry.kind.allowed(role) && domain.allows(entry.kind))
}
impl ToolKind {
    pub const fn os(self) -> bool {
        matches!(
            self,
            Self::OsInspect | Self::OsNavigate | Self::OsControl | Self::OsAction
        )
    }
    pub const fn mutation(self) -> bool {
        matches!(
            self,
            Self::OsControl | Self::OsAction | Self::StudioPatch | Self::StudioAuthoring
        )
    }
    pub const fn allowed(self, role: Role) -> bool {
        match role {
            Role::Router => !self.mutation(),
            Role::Os => self.os(),
            Role::Studio => !self.os(),
            Role::Reviewer => matches!(self, Self::StudioInspect | Self::StudioValidate),
        }
    }
}
/// Commands are already typed when they cross the tool boundary. The model
/// cannot supply an arbitrary function name, code string, capability or grant.
#[derive(Clone, Eq, PartialEq)]
pub enum Tool {
    OsInspect(Topic),
    OsNavigate(Screen),
    OsControl {
        control: Control,
        enabled: bool,
    },
    OsAction(actions::Request),
    StudioInspect(ProjectRevision),
    StudioValidate(ProjectRevision),
    StudioNavigate {
        project: ProjectRevision,
        page: gen_studio::Id,
    },
    StudioPatch {
        project: ProjectRevision,
        commands: Vec<Command>,
    },
    StudioAuthoring(AuthoringRequest),
}
impl Tool {
    pub const fn kind(&self) -> ToolKind {
        match self {
            Self::OsInspect(_) => ToolKind::OsInspect,
            Self::OsNavigate(_) => ToolKind::OsNavigate,
            Self::OsControl { .. } => ToolKind::OsControl,
            Self::OsAction(_) => ToolKind::OsAction,
            Self::StudioInspect(_) => ToolKind::StudioInspect,
            Self::StudioValidate(_) => ToolKind::StudioValidate,
            Self::StudioNavigate { .. } => ToolKind::StudioNavigate,
            Self::StudioPatch { .. } => ToolKind::StudioPatch,
            Self::StudioAuthoring(_) => ToolKind::StudioAuthoring,
        }
    }
    pub fn project(&self) -> Option<ProjectRevision> {
        match self {
            Self::StudioInspect(p)
            | Self::StudioValidate(p)
            | Self::StudioNavigate { project: p, .. }
            | Self::StudioPatch { project: p, .. } => Some(*p),
            Self::StudioAuthoring(r) => Some(r.project),
            _ => None,
        }
    }
    pub fn validate_scope(&self, scope: Scope) -> Result<()> {
        if self.project().is_some() && self.project() != scope.project {
            return Err(Error::Stale);
        }
        if let Self::StudioPatch { commands, .. } = self
            && (commands.is_empty() || commands.len() > crate::TOOL_BATCH)
        {
            return Err(Error::Capacity);
        }
        if let Self::StudioAuthoring(request) = self {
            request.validate().map_err(|_| Error::Invalid)?;
        }
        Ok(())
    }
}
impl core::fmt::Debug for Tool {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Tool")
            .field("kind", &self.kind())
            .finish_non_exhaustive()
    }
}
impl Drop for Tool {
    fn drop(&mut self) {
        if let Self::OsAction(request) = self {
            request.invocation.clear();
        }
        // Studio Command/Step/Binding/Value own their common private erasure.
    }
}
#[derive(Clone, Eq, PartialEq)]
pub struct Call {
    pub tool: Tool,
    pub intention: Words<96>,
}
impl core::fmt::Debug for Call {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Call")
            .field("kind", &self.tool.kind())
            .finish_non_exhaustive()
    }
}
pub struct ToolRequest<'a> {
    pub stamp: Stamp,
    pub call: &'a Call,
}

/// Created only by the orchestrator after a trusted UI decision for this exact
/// stamp. It is not serializable, cloneable, constructible by JSON or reusable.
pub struct Permit {
    stamp: Stamp,
    reviewed: bool,
}
impl Permit {
    pub(crate) const fn issue(stamp: Stamp, reviewed: bool) -> Self {
        Self { stamp, reviewed }
    }
    pub const fn stamp(&self) -> Stamp {
        self.stamp
    }
    pub fn permits(&self, request: &ToolRequest<'_>) -> bool {
        self.stamp == request.stamp && (!request.call.tool.kind().mutation() || self.reviewed)
    }
    pub const fn reviewed(&self) -> bool {
        self.reviewed
    }
}
