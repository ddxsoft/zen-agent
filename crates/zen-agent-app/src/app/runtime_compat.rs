use std::sync::Arc;

use crate::app::composition::RuntimeArchitecture;
use crate::session_runtime::SessionRuntimeAppService;

/// Type-erased compatibility shell for legacy facade call sites (M1 transitional).
#[derive(Clone)]
pub(crate) struct CompatFacadeHolder {
    inner: Arc<dyn CompatFacadeRef + Send + Sync>,
}

impl std::fmt::Debug for CompatFacadeHolder {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("CompatFacadeHolder")
    }
}

impl CompatFacadeHolder {
    pub(crate) fn from_facade<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >(
        facade: SessionRuntimeAppService<
            S,
            E,
            T,
            TE,
            TC,
            AR,
            BJ,
            N,
            P,
            R,
            X,
            M,
            Y,
            Z,
            Q,
            K,
            H,
            I,
            J,
            L,
            G,
            U,
        >,
    ) -> Self
    where
        S: Clone + Send + Sync + 'static,
        E: Clone + Send + Sync + 'static,
        T: Clone + Send + Sync + 'static,
        TE: Clone + Send + Sync + 'static,
        TC: Clone + Send + Sync + 'static,
        AR: Clone + Send + Sync + 'static,
        BJ: Send + Sync + 'static,
        N: Send + Sync + 'static,
        P: Clone + Send + Sync + 'static,
        R: Clone + Send + Sync + 'static,
        X: Clone + Send + Sync + 'static,
        M: Clone + Send + Sync + 'static,
        Y: Clone + Send + Sync + 'static,
        Z: Clone + Send + Sync + 'static,
        Q: Clone + Send + Sync + 'static,
        K: Clone + Send + Sync + 'static,
        H: Clone + Send + Sync + 'static,
        I: Clone + Send + Sync + 'static,
        J: Clone + Send + Sync + 'static,
        L: Clone + Send + Sync + 'static,
        G: Clone + Send + Sync + 'static,
        U: Clone + Send + Sync + 'static,
    {
        Self {
            inner: Arc::new(CompatFacadeBox { facade }),
        }
    }

    pub(crate) fn downcast_ref<T: 'static>(&self) -> Option<&T> {
        self.inner.as_any().downcast_ref()
    }
}

trait CompatFacadeRef: Send + Sync {
    fn as_any(&self) -> &dyn std::any::Any;
    fn architecture(&self) -> &RuntimeArchitecture;
}

struct CompatFacadeBox<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> {
    facade: SessionRuntimeAppService<
        S,
        E,
        T,
        TE,
        TC,
        AR,
        BJ,
        N,
        P,
        R,
        X,
        M,
        Y,
        Z,
        Q,
        K,
        H,
        I,
        J,
        L,
        G,
        U,
    >,
}

impl<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U> CompatFacadeRef
    for CompatFacadeBox<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>
where
    S: Send + Sync + 'static,
    E: Send + Sync + 'static,
    T: Send + Sync + 'static,
    TE: Send + Sync + 'static,
    TC: Send + Sync + 'static,
    AR: Send + Sync + 'static,
    BJ: Send + Sync + 'static,
    N: Send + Sync + 'static,
    P: Send + Sync + 'static,
    R: Send + Sync + 'static,
    X: Send + Sync + 'static,
    M: Send + Sync + 'static,
    Y: Send + Sync + 'static,
    Z: Send + Sync + 'static,
    Q: Send + Sync + 'static,
    K: Send + Sync + 'static,
    H: Send + Sync + 'static,
    I: Send + Sync + 'static,
    J: Send + Sync + 'static,
    L: Send + Sync + 'static,
    G: Send + Sync + 'static,
    U: Send + Sync + 'static,
    SessionRuntimeAppService<S, E, T, TE, TC, AR, BJ, N, P, R, X, M, Y, Z, Q, K, H, I, J, L, G, U>:
        'static,
{
    fn as_any(&self) -> &dyn std::any::Any {
        &self.facade
    }

    fn architecture(&self) -> &RuntimeArchitecture {
        self.facade.runtime_architecture_ref()
    }
}
