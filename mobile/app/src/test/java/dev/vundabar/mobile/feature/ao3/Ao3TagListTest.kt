package dev.vundabar.mobile.feature.ao3

import org.junit.Assert.assertEquals
import org.junit.Test

class Ao3TagListTest {

    @Test
    fun parseSplitsTrimsAndDeduplicatesCaseInsensitively() {
        assertEquals(
            listOf("Fluff", "Angst", "Slow Burn"),
            Ao3TagList.parse(" Fluff, Angst , fluff, Slow Burn, "),
        )
        assertEquals(emptyList<String>(), Ao3TagList.parse(""))
    }

    @Test
    fun addAndRemoveKeepOrderAndNormalizeInput() {
        val tags = Ao3TagList.add(listOf("Fluff"), "Angst, fluff")
        assertEquals(listOf("Fluff", "Angst"), tags)
        assertEquals(listOf("Angst"), Ao3TagList.remove(tags, "fluff"))
        assertEquals("", Ao3TagList.join(emptyList()))
        assertEquals("Fluff, Angst", Ao3TagList.join(tags))
    }
}
