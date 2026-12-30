package dev.vundabar.mobile.core.network

import dev.vundabar.mobile.core.auth.ActiveServerSlot
import dev.vundabar.mobile.core.auth.ServerUrlPreference
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class ServerEndpointSelectorTest {
    @Test
    fun preferMainUsesMainWhenReachableAndFallsBackWhenDown() {
        assertEquals(
            ActiveServerSlot.Main,
            EndpointSelectionPolicy.resolveSlot(
                preference = ServerUrlPreference.PreferMain,
                hasSecondary = true,
                mainOk = true,
                secondaryEligible = true,
                current = ActiveServerSlot.Secondary,
            ),
        )
        assertEquals(
            ActiveServerSlot.Secondary,
            EndpointSelectionPolicy.resolveSlot(
                preference = ServerUrlPreference.PreferMain,
                hasSecondary = true,
                mainOk = false,
                secondaryEligible = true,
                current = ActiveServerSlot.Main,
            ),
        )
        // Never fails over to an unverified/mismatched Secondary.
        assertEquals(
            ActiveServerSlot.Main,
            EndpointSelectionPolicy.resolveSlot(
                preference = ServerUrlPreference.PreferMain,
                hasSecondary = true,
                mainOk = false,
                secondaryEligible = false,
                current = ActiveServerSlot.Main,
            ),
        )
    }

    @Test
    fun preferSecondaryUsesEligibleSecondaryFirstAndFallsBackToMain() {
        assertEquals(
            ActiveServerSlot.Secondary,
            EndpointSelectionPolicy.resolveSlot(
                preference = ServerUrlPreference.PreferSecondary,
                hasSecondary = true,
                mainOk = true,
                secondaryEligible = true,
                current = ActiveServerSlot.Main,
            ),
        )
        assertEquals(
            ActiveServerSlot.Main,
            EndpointSelectionPolicy.resolveSlot(
                preference = ServerUrlPreference.PreferSecondary,
                hasSecondary = true,
                mainOk = true,
                secondaryEligible = false,
                current = ActiveServerSlot.Secondary,
            ),
        )
        assertEquals(
            ActiveServerSlot.Main,
            EndpointSelectionPolicy.resolveSlot(
                preference = ServerUrlPreference.PreferSecondary,
                hasSecondary = false,
                mainOk = false,
                secondaryEligible = false,
                current = ActiveServerSlot.Main,
            ),
        )
    }

    @Test
    fun strictInstanceIdMatchingRejectsMissingOrDifferentServer() {
        assertTrue(EndpointSelectionPolicy.isSecondaryInstanceEligible("uuid-1", "uuid-1"))
        assertFalse(EndpointSelectionPolicy.isSecondaryInstanceEligible("uuid-1", "uuid-2"))
        assertFalse(EndpointSelectionPolicy.isSecondaryInstanceEligible("uuid-1", null))
        assertFalse(EndpointSelectionPolicy.isSecondaryInstanceEligible("uuid-1", ""))
        // External/legacy server with no instance_id on either side stays compatible.
        assertTrue(EndpointSelectionPolicy.isSecondaryInstanceEligible(null, null))
        assertFalse(EndpointSelectionPolicy.isSecondaryInstanceEligible(null, "uuid-2"))
    }
}
