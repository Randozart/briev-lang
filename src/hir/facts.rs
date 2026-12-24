// SPDX-License-Identifier: Apache-2.0 WITH LLVM-exception
//! H3a unified HIR fact projection. One build entry point feeds every ported
//! analysis; individual fact families remain independently testable.

use super::constructors::{HirConstructorFacts, build_constructor_facts};
use super::fact_layer::{
    AliasFact, ConsumeOutcome, ConsumerId, ConsumerRegistry, EffectSummary, FactContext, FactId,
    FactRecord, FactStatus, HirFactLayer, LoopFact, OwnershipFact, RangeFact, RevisionId,
    build_fact_layer,
};
use super::ownership::{HirValueFacts, build_value_facts};
use super::program::HirProgram;
use super::sinks::{HirSinkFacts, build_sink_facts};
use super::tail_calls::{HirTailCallFacts, build_tail_call_facts};
use super::type_facts::{HirTypeFacts, build_type_facts};

#[derive(Debug, Clone, Default, PartialEq)]
pub struct HirFacts {
    pub values: HirValueFacts,
    pub sinks: HirSinkFacts,
    pub types: HirTypeFacts,
    pub constructors: HirConstructorFacts,
    pub tail_calls: HirTailCallFacts,
}

pub fn build_facts(program: &HirProgram) -> HirFacts {
    HirFacts {
        values: build_value_facts(program),
        sinks: build_sink_facts(program),
        types: build_type_facts(program),
        constructors: build_constructor_facts(program),
        tail_calls: build_tail_call_facts(program),
    }
}

/// Immutable projection tied to the revision under audit. Detached callers
/// can still use `build_facts` when they need an owned snapshot.
///
/// ```compile_fail,E0502
/// use briev_compiler::hir::{HirProgram, FactView};
/// let mut program = HirProgram::default();
/// let view = FactView::new(&program);
/// program.callables.clear();
/// assert!(view.program().callables.is_empty());
/// ```
pub struct FactView<'a> {
    program: &'a HirProgram,
    facts: HirFacts,
    layer: HirFactLayer,
}

impl<'a> FactView<'a> {
    pub fn new(program: &'a HirProgram) -> Self {
        Self::with_context(program, FactContext::default())
    }

    pub fn with_context(program: &'a HirProgram, context: FactContext) -> Self {
        let layer = build_fact_layer(program, context);
        Self {
            program,
            facts: build_facts(program),
            layer,
        }
    }

    pub fn program(&self) -> &'a HirProgram {
        self.program
    }

    pub fn facts(&self) -> &HirFacts {
        &self.facts
    }

    pub fn layer(&self) -> &HirFactLayer {
        &self.layer
    }

    pub fn current_version(
        &self,
        value: &super::ownership::HirValueKey,
    ) -> Option<super::fact_layer::ValueVersion> {
        self.layer.current_version(value)
    }

    pub fn revision(&self) -> RevisionId {
        self.layer.revision()
    }

    pub fn effects_for_callable(
        &self,
        callable: super::ids::DefId,
    ) -> FactStatus<&FactRecord<EffectSummary>> {
        self.layer.effects_for_callable(callable)
    }

    pub fn effect_summary_for_callable(
        &self,
        callable: super::ids::DefId,
    ) -> FactStatus<&EffectSummary> {
        self.layer.effect_summary_for_callable(callable)
    }

    pub fn effects_for_call(
        &self,
        call: super::ids::NodeId,
    ) -> FactStatus<&FactRecord<EffectSummary>> {
        self.layer.effects_for_call(call)
    }

    pub fn purity_for_callable(&self, callable: super::ids::DefId) -> FactStatus<bool> {
        self.layer.purity_for_callable(callable)
    }

    pub fn alias(
        &self,
        value: &super::fact_layer::ValueVersion,
    ) -> FactStatus<&FactRecord<AliasFact>> {
        self.layer.alias(value)
    }

    pub fn alias_at_current(
        &self,
        value: &super::ownership::HirValueKey,
    ) -> FactStatus<&FactRecord<AliasFact>> {
        self.layer.alias_at_current(value)
    }

    pub fn ownership(
        &self,
        value: &super::fact_layer::ValueVersion,
    ) -> FactStatus<&FactRecord<OwnershipFact>> {
        self.layer.ownership(value)
    }

    pub fn ownership_at_current(
        &self,
        value: &super::ownership::HirValueKey,
    ) -> FactStatus<&FactRecord<OwnershipFact>> {
        self.layer.ownership_at_current(value)
    }

    pub fn range(
        &self,
        value: &super::fact_layer::ValueVersion,
    ) -> FactStatus<&FactRecord<RangeFact>> {
        self.layer.range(value)
    }

    pub fn range_at_current(
        &self,
        value: &super::ownership::HirValueKey,
    ) -> FactStatus<&FactRecord<RangeFact>> {
        self.layer.range_at_current(value)
    }

    pub fn loop_fact(&self, callable: super::ids::DefId) -> FactStatus<&FactRecord<LoopFact>> {
        self.layer.loop_fact(callable)
    }

    pub fn is_current(&self, id: &FactId) -> bool {
        self.layer.is_current(id)
    }

    pub fn status_of(&self, id: &FactId) -> FactStatus<()> {
        self.layer.status_of(id)
    }

    pub fn consume(
        &self,
        registry: &mut ConsumerRegistry,
        consumer: &ConsumerId,
        id: &FactId,
        obligation: &str,
    ) -> ConsumeOutcome {
        self.layer.consume(registry, consumer, id, obligation)
    }

    pub fn record_emitted_anyway(
        &self,
        registry: &mut ConsumerRegistry,
        consumer: &ConsumerId,
        id: &FactId,
        obligation: &str,
        reason: &str,
    ) -> bool {
        if registry.revision != self.revision() || !registry.allows(consumer, id.key.domain()) {
            return false;
        }
        registry.record_emitted_anyway(id.clone(), consumer.clone(), obligation, reason);
        true
    }
}
