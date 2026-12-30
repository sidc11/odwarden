from odoo import api, fields, models
from odoo.exceptions import UserError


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

    def action_report_lost(self, reason):
        """Called by the button in the portal.

        :param str reason: what happened, in the words of the borrower
        """
        self.check_access('read')
        reason = (reason or '').strip()
        if len(reason) < 10:
            raise UserError(self.env._("Please tell us what happened."))
        if len(reason) > 1000:
            raise UserError(self.env._("Please use at most 1000 characters."))
        today = fields.Date.context_today(self)
        for loan in self:
            body = self.env._(
                "Reported as lost on %(date)s: %(reason)s",
                date=today,
                reason=reason,
            )
            loan.sudo().message_post(body=body)
            loan.sudo().write({'state': 'returned', 'date_returned': today, 'fee': 0.0})
            loan.book_id.sudo().state = 'lost'
