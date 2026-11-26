use super::*;

/// The hook points. Each does nothing in Sunrise.
impl Game<'_> {
    /// `Entity.positionRider` as the vehicle type's entity part answers it. Both sides.
    pub(in crate::game) fn native_rider_position(
        &self,
        call: mod_api::__private::RiderPositionCall<'_>,
        entity_kind: &str,
    ) {
        self.fire_rider_position(call, entity_kind);
    }
}
