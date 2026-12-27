use std::time::Duration;

use smithay::{
    backend::{
        allocator::dmabuf::Dmabuf,
        drm::{DrmDeviceFd, DrmNode, NodeType},
        egl::EGLDevice,
        renderer::{ImportDma, gles::GlesRenderer},
    },
    delegate_data_control, delegate_dmabuf, delegate_drm_syncobj, delegate_presentation,
    delegate_primary_selection, delegate_single_pixel_buffer, delegate_viewporter,
    delegate_xdg_activation,
    reexports::wayland_server::{DisplayHandle, protocol::wl_surface::WlSurface},
    wayland::{
        dmabuf::{DmabufFeedbackBuilder, DmabufGlobal, DmabufHandler, DmabufState, ImportNotifier},
        drm_syncobj::{DrmSyncobjHandler, DrmSyncobjState, supports_syncobj_eventfd},
        presentation::PresentationState,
        selection::{
            primary_selection::{PrimarySelectionHandler, PrimarySelectionState},
            wlr_data_control::{DataControlHandler, DataControlState},
        },
        single_pixel_buffer::SinglePixelBufferState,
        viewporter::ViewporterState,
        xdg_activation::{
            XdgActivationHandler, XdgActivationState, XdgActivationToken, XdgActivationTokenData,
        },
    },
};

use crate::{core::input_protocols, state::Lume};

pub struct Protocols {
    pub primary: PrimarySelectionState,
    control: DataControlState,
    activation: XdgActivationState,
    dmabuf: DmabufState,
    pub imports: Vec<(Dmabuf, ImportNotifier)>,
    _viewporter: ViewporterState,
    _single_pixel: SinglePixelBufferState,
    syncobj: Option<DrmSyncobjState>,
    presentation: Option<PresentationState>,
}

/// `CLOCK_MONOTONIC`, the clock of the page flip times.
const CLOCK: u32 = 1;

impl Protocols {
    pub fn new(display: &DisplayHandle) -> Self {
        let primary = PrimarySelectionState::new::<Lume>(display);
        let control = DataControlState::new::<Lume, _>(display, Some(&primary), |client| {
            !input_protocols::sandboxed(client)
        });
        Self {
            primary,
            control,
            activation: XdgActivationState::new::<Lume>(display),
            dmabuf: DmabufState::new(),
            imports: Vec::new(),
            _viewporter: ViewporterState::new::<Lume>(display),
            _single_pixel: SinglePixelBufferState::new::<Lume>(display),
            syncobj: None,
            presentation: None,
        }
    }

    pub fn enable_dmabuf(
        &mut self,
        display: &DisplayHandle,
        renderer: &GlesRenderer,
        device: Option<&DrmDeviceFd>,
    ) {
        let formats: Vec<_> = renderer.dmabuf_formats().into_iter().collect();
        // The node of the card that renders, which is not always the first one.
        let of_card = device.and_then(|device| {
            DrmNode::from_file(device)
                .ok()?
                .node_with_type(NodeType::Render)?
                .ok()
        });
        let feedback = of_card
            .or_else(|| {
                EGLDevice::device_for_display(renderer.egl_context().display())
                    .ok()?
                    .try_get_render_node()
                    .ok()?
            })
            .and_then(|node| {
                DmabufFeedbackBuilder::new(node.dev_id(), formats.clone())
                    .build()
                    .ok()
            });
        match feedback {
            Some(feedback) => {
                self.dmabuf
                    .create_global_with_default_feedback::<Lume>(display, &feedback);
            }
            None => {
                self.dmabuf.create_global::<Lume>(display, formats);
            }
        }
    }

    /// What only a real display offers: page flip times, and explicit
    /// synchronization when the kernel can wait for it.
    pub fn enable_display(&mut self, display: &DisplayHandle, device: &DrmDeviceFd) {
        self.presentation = Some(PresentationState::new::<Lume>(display, CLOCK));
        if supports_syncobj_eventfd(device) {
            self.syncobj = Some(DrmSyncobjState::new::<Lume>(display, device.clone()));
        }
    }

    pub fn import_pending(&mut self, renderer: &mut GlesRenderer) {
        for (dmabuf, notifier) in self.imports.drain(..) {
            if renderer.import_dmabuf(&dmabuf, None).is_ok() {
                if let Err(error) = notifier.successful::<Lume>() {
                    eprintln!("video buffer lost: {error}");
                }
            } else {
                notifier.failed();
            }
        }
    }
}

impl DmabufHandler for Lume {
    fn dmabuf_state(&mut self) -> &mut DmabufState {
        &mut self.globals.protocols.dmabuf
    }

    fn dmabuf_imported(
        &mut self,
        _global: &DmabufGlobal,
        dmabuf: Dmabuf,
        notifier: ImportNotifier,
    ) {
        self.globals.protocols.imports.push((dmabuf, notifier));
    }
}

impl DrmSyncobjHandler for Lume {
    fn drm_syncobj_state(&mut self) -> Option<&mut DrmSyncobjState> {
        self.globals.protocols.syncobj.as_mut()
    }
}

impl PrimarySelectionHandler for Lume {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.globals.protocols.primary
    }
}

impl DataControlHandler for Lume {
    fn data_control_state(&self) -> &DataControlState {
        &self.globals.protocols.control
    }
}

const ACTIVATION_LIFETIME: Duration = Duration::from_secs(10);

impl Lume {
    /// The library keeps every token, and each token keeps the surface of the
    /// window that asked for it, so old ones have to be dropped here.
    pub fn expire_activation_tokens(&mut self) {
        self.globals
            .protocols
            .activation
            .retain_tokens(|_, data| data.timestamp.elapsed() < ACTIVATION_LIFETIME);
    }
}

impl XdgActivationHandler for Lume {
    fn activation_state(&mut self) -> &mut XdgActivationState {
        &mut self.globals.protocols.activation
    }

    fn token_created(&mut self, _token: XdgActivationToken, _data: XdgActivationTokenData) -> bool {
        self.expire_activation_tokens();
        true
    }

    fn request_activation(
        &mut self,
        _token: XdgActivationToken,
        data: XdgActivationTokenData,
        surface: WlSurface,
    ) {
        if data.timestamp.elapsed() < ACTIVATION_LIFETIME
            && let Some(window) = self.window_for(&surface)
        {
            self.window_arrived();
            self.focus(Some(window));
        }
    }
}

delegate_dmabuf!(Lume);
delegate_drm_syncobj!(Lume);
delegate_presentation!(Lume);
delegate_primary_selection!(Lume);
delegate_data_control!(Lume);
delegate_viewporter!(Lume);
delegate_single_pixel_buffer!(Lume);
delegate_xdg_activation!(Lume);
