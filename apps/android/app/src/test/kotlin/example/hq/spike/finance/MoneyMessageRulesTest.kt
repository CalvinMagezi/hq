package example.hq.spike.finance

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MoneyMessageRulesTest {
    @Test fun sentAndReceivedMobileMoneyMessagesMatch() {
        listOf(
            "You have sent UGX 1,234 to <NAME>. Fee: UGX 12. New balance: UGX 9,000. ID: 000000001.",
            "You have received UGX 2,000 from <NAME>. Reason: rent. ID: 000000002.",
            "You have paid <NAME> 000000 UGX 3,000. New balance: UGX 4,000. ID: 000000003.",
        ).forEach { assertTrue(it, MoneyMessageRules.looksLikeMoneyMessage(it)) }
    }

    @Test fun withdrawalsCashOutBalancesAndIdsMatch() {
        listOf(
            "You have withdrawn UGX 5,000 at a fee of UGX 50 from your mobile money account.",
            "Cash out of UGX 5,000 at <AGENT> is complete. Your new balance is UGX 1,000.",
            "Airtel Money: requested a withdrawal of 4,000 UGX.",
            "You withdrew UGX 1,500 at <AGENT>.",
            "Your balance is now UGX 7,500.",
            "UGX 8,000 was sent. Transaction ID: 000000004.",
            "A bundle purchase of UGX 2,500 was made. ID: 000000005.",
        ).forEach { assertTrue(it, MoneyMessageRules.looksLikeMoneyMessage(it)) }
    }

    @Test fun airtelPaidWithTidAndBalMatches() {
        val message = "PAID. TID 123. UGX 9,000 to <NAME> Charge UGX 100. Bal UGX 9"
        assertTrue(message, MoneyMessageRules.looksLikeMoneyMessage(message))
    }

    @Test fun ordinaryPriceMentionsDoNotMatch() {
        listOf(
            "",
            "   ",
            "The phone costs UGX 1,200,000.",
            "Lunch was UGX 15,000 at the corner cafe.",
            "Rent is UGX 700,000 and it is due on Friday.",
            "Buy milk for UGX 5,000.",
            "We paid UGX 20,000 for the tickets yesterday.",
            "Order 123456789 is ready for pickup.",
            "The balance of the budget is not decided yet.",
            "Let us meet at 5.",
        ).forEach { assertFalse(it, MoneyMessageRules.looksLikeMoneyMessage(it)) }
    }
}
