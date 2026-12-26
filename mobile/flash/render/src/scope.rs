//! Stands in for `wgpu-profiler`, which has no release for this wgpu: passes through, times nothing.
use std::ops::{Deref, DerefMut};

pub enum Scope<'a, R> {
    Borrowed(&'a mut R),
    Owned(R),
}

impl<'a, R> Scope<'a, R> {
    pub fn new(recorder: &'a mut R) -> Self {
        Self::Borrowed(recorder)
    }

    pub fn scope(&mut self, _label: &str) -> Scope<'_, R> {
        Scope::Borrowed(self)
    }
}

impl Scope<'_, wgpu::CommandEncoder> {
    pub fn scoped_render_pass<'s>(
        &'s mut self,
        _label: &str,
        descriptor: wgpu::RenderPassDescriptor<'_>,
    ) -> Scope<'s, wgpu::RenderPass<'s>> {
        Scope::Owned(self.begin_render_pass(&descriptor))
    }
}

impl<R> Deref for Scope<'_, R> {
    type Target = R;
    fn deref(&self) -> &R {
        match self {
            Self::Borrowed(recorder) => recorder,
            Self::Owned(recorder) => recorder,
        }
    }
}

impl<R> DerefMut for Scope<'_, R> {
    fn deref_mut(&mut self) -> &mut R {
        match self {
            Self::Borrowed(recorder) => recorder,
            Self::Owned(recorder) => recorder,
        }
    }
}
