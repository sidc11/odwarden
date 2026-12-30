import logging

from odoo import api, fields, models
from odoo.tools import SQL

_logger = logging.getLogger(__name__)


class LibraryLoan(models.Model):
    _name = 'library.loan'
    _description = "Loan"
    _inherit = ['mail.thread', 'portal.mixin']
    _order = 'date_due desc, id desc'

    book_id = fields.Many2one('library.book', required=True, index=True, ondelete='restrict')
    company_id = fields.Many2one(related='book_id.company_id', store=True, index=True)
    borrower_id = fields.Many2one('res.partner', required=True, index=True)
    date_due = fields.Date(required=True)
    date_returned = fields.Date()
    days = fields.Integer(default=14)
    fee = fields.Float()
    note = fields.Text()
    state = fields.Selection(
        [('open', "Open"), ('returned', "Returned"), ('late', "Late")],
        default='open', required=True, index=True,
    )

    def action_return(self):
        self.write({'state': 'returned', 'date_returned': fields.Date.context_today(self)})

    def _shift_due_dates(self, days):
        """Move the dates of many loans, for example when the library is closed.

        One query is much faster here: a library has up to 200,000 open loans.
        """
        if not self:
            return
        days = int(days)
        self.check_access('write')
        by_state = self.grouped('state')
        # The ORM must forget the dates and write what is pending first.
        self.invalidate_recordset(['date_due'])
        for state, loans in by_state.items():
            _logger.info(
                "Moving %s loans in state %s by %s days",
                len(loans),
                state,
                days,
            )
        open_loans = by_state.get('open', self.browse())
        late_loans = by_state.get('late', self.browse())
        loans = open_loans | late_loans
        if not loans:
            return
        self.env.execute_query(SQL(
            "UPDATE library_loan SET date_due = date_due + %s WHERE id = ANY(%s)", days, loans.ids,
        ))
        loans.modified(['date_due'])
